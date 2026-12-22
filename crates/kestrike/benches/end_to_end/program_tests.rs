//! The program's cases over the double: the first activation, the run of a small tape through
//! the driver and the adapter, the lines the program prints and its exit status. The tape is
//! the fixture's: `fixture/workload.json` with the plan and the tape that the tools crate's
//! `measure-drive plan` and `measure-tape tape` give for it at seed 1. Its steady section holds
//! 40 GETs, 35 of them of the eight keys of the load and one of each of five new keys.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use kestrike::native::hosted::Outcome;
use sha2::{Digest as _, Sha256};

use super::adapter::Adapter;
use super::client::{Admission, Bound, Client, Counters, Decided, Decision};
use super::double_tests::{Call, Double, Step};
use super::driver::drive;
use super::plan::Plan;
use super::program::{Order, order, ran};
use super::samples::{Pair, Patches, Phase};
use super::settings::Settings;
use super::settings_tests::{LINES, text};
use super::tape::Tape;

const PLAN: &str = include_str!("fixture/plan");
const TAPE: &str = include_str!("fixture/tape");

/// Four digests in the form a pair takes, each of its own digits: the client's install and
/// commit, then the owner's.
const DIGESTS: [&str; 4] = [
    "abababababababababababababababababababababababababababababababab",
    "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
    "efefefefefefefefefefefefefefefefefefefefefefefefefefefefefefefef",
    "0101010101010101010101010101010101010101010101010101010101010101",
];

/// The pair of the install digest `install` and the commit digest `commit`.
fn pair(install: &str, commit: &str) -> Pair {
    Pair::new(Some(install), commit).expect("a pair of two digests")
}

/// The text of a pair in a samples header.
fn stated(install: &str, commit: &str) -> String {
    format!("{{\"install\":\"{install}\",\"commit\":\"{commit}\"}}")
}

/// A fresh directory of the case `name` under the scratch root.
fn scratch(name: &str) -> PathBuf {
    let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let dir = base.join(format!("kestrike-end-to-end-{name}-{}", std::process::id()));
    fs::create_dir(&dir).expect("premise: a fresh directory of this case");
    dir
}

/// The fixture's tape under its plan.
fn tape() -> Tape {
    let plan = Plan::read(PLAN).expect("the fixture's plan reads");
    Tape::read(TAPE, plan).expect("the fixture's tape reads")
}

/// An order of the fixture's tape with the settings of the reader's cases, the samples file at
/// `samples` and one patch set for the client and for the owner: one digest in each of the
/// four places, the one form of `patches` whose file the pair program reads.
fn ordered(load: bool, samples: &Path) -> Order {
    let mut settings = Settings::read(&text(&LINES)).expect("the lines are a settings file");
    settings.samples = samples.to_owned();
    let patches = Patches {
        client: pair(DIGESTS[0], DIGESTS[0]),
        owner: Some(pair(DIGESTS[0], DIGESTS[0])),
    };
    Order {
        load,
        settings,
        tape: tape(),
        patches,
    }
}

/// A double that serves the fixture's tape: eight entries that hold the largest class, a clock
/// that steps 250 microseconds at each reading, a count of the poll's turns that starts at a
/// million, far above a run's own count of its calls, and rises by three with each snapshot,
/// and `active` as the answers of its peer rows.
fn serving(active: &[Option<bool>]) -> Double {
    let double = Double::default();
    {
        let mut table = double.0.borrow_mut();
        (table.entries, table.room, table.tick_us) = (8, 300_000, 250);
        table.active = active.iter().copied().collect();
        table.turns = Some(|call| Some(1_000_000 + 3 * call));
    }
    double
}

/// The rows of `phase` in the text of a samples file: the lines between its two phase lines.
fn rows<'t>(file: &'t str, phase: &str) -> Vec<&'t str> {
    let bound = |line: &&str| line.starts_with(&format!("{{\"phase\":\"{phase}\","));
    let lines = file.lines().skip_while(|line| !bound(line)).skip(1);
    lines.take_while(|line| !bound(line)).collect()
}

/// How many of `rows` hold both `op` and `outcome`.
fn count(rows: &[&str], op: &str, outcome: &str) -> usize {
    let held = |row: &&&str| row.contains(&format!("\"{op}\"")) && row.contains(outcome);
    rows.iter().filter(held).count()
}

/// ACTIVATION FIRST: the peer rows show no active session twice and then one, and the first
/// request reaches the handle behind that third read. With rows that never show one, and with
/// no peer row at all, the run ends at status 2 once `start_wait_us` has passed, with its
/// reason, no samples file and no request submitted: no key of the tape is spent. A program
/// that called the driver at once, or that created its file ahead of the wait, fails.
#[test]
fn the_first_request_is_offered_behind_the_first_active_session() {
    let dir = scratch("activation");
    let samples = dir.join("samples");
    let double = serving(&[Some(false), Some(false), Some(true)]);
    let ended = ran(double.clone(), &ordered(false, &samples), &mut Vec::new());
    assert_eq!(ended, (0, None));
    let calls = double.0.borrow().calls.clone();
    let rows = [Some(false), Some(false), Some(true)].map(Call::Active);
    assert_eq!(calls[..3], rows);
    let submit = |call: &Call| matches!(call, Call::Get(_) | Call::Lend | Call::Put(_));
    assert!(calls.iter().position(submit) > Some(2));
    fs::remove_file(&samples).expect("the run created its samples file");

    let none = "no peer row of the handle's counters shows an active session";
    let absent = "the handle's counters hold no peer row";
    for (rows, seen) in [(Some(false), none), (None, absent)] {
        let double = serving(&[rows]);
        let mut out = Vec::new();
        let ended = ran(double.clone(), &ordered(false, &samples), &mut out);
        let said = format!("{seen} inside start_wait_us, so no request was submitted");
        assert_eq!(ended, (2, Some(said)));
        assert!(!samples.exists() && out.is_empty());
        let calls = double.0.borrow().calls.clone();
        assert!(calls.len() > 1 && calls.iter().all(|call| *call == Call::Active(rows)));
    }
    fs::remove_dir(&dir).expect("the case's directory holds no file");
}

/// The whole path with no pair of hosts: the fixture's tape through the driver and the adapter
/// over the double closes its samples file at status 0. The program prints a `statuses` line
/// for each of the three measured phases and none for the read-back, and then the SHA-256 of
/// the file's bytes, which the case takes of the file itself. The header states each whole
/// number of the settings file, the adapter's two members, this build's word on debug
/// assertions and both pairs, of one patch set, as the pair program reads a file. The steady
/// rows are the tape's: 35 hits, five misses and five fills, each read back. Each of the eight
/// phase lines states the count of the poll's turns, and no count stands under the one ahead
/// of it.
///
/// Where `KESTRIKE_END_TO_END_KEEP` names a path, the case leaves a copy of the samples file
/// there, for the pair program to read.
#[test]
fn a_run_over_the_double_closes_a_samples_file_and_prints_its_lines() {
    let dir = scratch("closed");
    let samples = dir.join("samples");
    let mut out = Vec::new();
    let double = serving(&[Some(true)]);
    assert_eq!(ran(double, &ordered(false, &samples), &mut out), (0, None));
    let bytes = fs::read(&samples).expect("the run created its samples file");
    if let Some(keep) = std::env::var_os("KESTRIKE_END_TO_END_KEEP") {
        fs::copy(&samples, keep).expect("the copy for the pair program");
    }
    fs::remove_dir_all(&dir).expect("the case's directory");
    let digest: String = (Sha256::digest(&bytes).iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let printed = format!(
        "statuses load {{}}\nstatuses steady {{}}\nstatuses saturation {{}}\nsamples_sha256 {digest}\n"
    );
    assert_eq!(String::from_utf8(out).as_deref(), Ok(&printed[..]));

    let file = String::from_utf8(bytes).expect("a samples file is text");
    let header = file.lines().next().expect("the header");
    let numbers = LINES
        .iter()
        .filter(|(_, value)| value.parse::<u64>().is_ok());
    for (name, value) in numbers {
        assert!(header.contains(&format!("\"{name}\":{value}")), "{name}");
    }
    let one = stated(DIGESTS[0], DIGESTS[0]);
    for member in [
        "\"put_refused_statuses\":2040".to_owned(),
        "\"put_staging_copies\":1".to_owned(),
        format!("\"patches\":{{\"client\":{one},\"owner\":{one}}}"),
        format!("\"debug_assertions\":{}}}", cfg!(debug_assertions)),
    ] {
        assert!(header.contains(&member), "{member} in {header}");
    }

    let steady = rows(&file, "steady");
    let counted = [
        ("get", "\"hit\""),
        ("get", "\"miss\""),
        ("fill", "\"acked\""),
    ];
    assert_eq!(
        counted.map(|(op, outcome)| count(&steady, op, outcome)),
        [35, 5, 5]
    );
    assert_eq!(count(&rows(&file, "load"), "fill", "\"acked\""), 8);
    assert!(file.ends_with("\"fills\":13,\"read_back\":5}}\n"), "{file}");

    let turned = turned(&file);
    assert_eq!(turned.len(), 8);
    assert!(turned.iter().all(Option::is_some), "{turned:?}");
    assert!(turned.is_sorted(), "{turned:?}");
}

/// The samples file of a run of the fixture's tape on `client`, which closes.
fn driven(client: &mut impl Client) -> String {
    let mut file = Vec::new();
    let ended = drive(client, &tape(), cfg!(debug_assertions), None, &mut file);
    assert!(ended.is_ok(), "{ended:?}");
    String::from_utf8(file).expect("a samples file is text")
}

/// The count of the poll's turns that each phase line of `file` states.
fn turned(file: &str) -> Vec<Option<u64>> {
    let turns = |line: &str| -> Option<u64> {
        let (_, count) = line.split_once(",\"poll_turns\":")?;
        count.strip_suffix('}')?.parse().ok()
    };
    let bounds = file.lines().filter(|line| line.starts_with("{\"phase\":"));
    bounds.map(turns).collect()
}

/// An adapter over a double that serves the fixture's tape.
fn adapter(double: &Double) -> Adapter<Double> {
    let settings = Settings::read(&text(&LINES)).expect("the lines are a settings file");
    Adapter::new(double.clone(), settings.tuning, settings.members)
}

/// A planted adapter that keeps the interface's provided body of `bound`: it states no thread
/// of a runtime.
struct Unbound(Adapter<Double>);

/// A planted adapter that hands a failed get over as a miss.
struct Missed(Adapter<Double>, BTreeSet<u64>);

impl Client for Unbound {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.0.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.0.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        self.0.poll(decided);
    }

    fn members(&self) -> std::collections::BTreeMap<String, u64> {
        self.0.members()
    }

    fn now_us(&self) -> u64 {
        self.0.now_us()
    }

    fn unix_us(&self) -> u64 {
        self.0.unix_us()
    }
}

impl Client for Missed {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        let admission = self.0.get(token, key);
        if admission == Admission::Admitted {
            self.1.insert(token);
        }
        admission
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.0.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        let from = decided.len();
        self.0.poll(decided);
        for one in &mut decided[from..] {
            if one.decision == Decision::Failed && self.1.contains(&one.token) {
                one.decision = Decision::Miss;
            }
        }
    }

    fn members(&self) -> std::collections::BTreeMap<String, u64> {
        self.0.members()
    }

    fn now_us(&self) -> u64 {
        self.0.now_us()
    }

    fn unix_us(&self) -> u64 {
        self.0.unix_us()
    }

    fn bound(&mut self, phase: Phase, bound: Bound) -> Counters {
        self.0.bound(phase, bound)
    }
}

/// A phase line states the runtime's count of its polling thread's turns as the handle gives
/// it at that bound: the double counts a million turns and three more for each snapshot, and
/// a run asks eight bounds. Two controls: a double whose count falls once gives a file in
/// which a count stands under the one ahead of it, which the check of the case above
/// refuses; and an adapter that keeps the interface's provided body states the runtime's
/// count on no line, whichever thread or none that body names.
#[test]
fn a_phase_line_states_the_runtime_s_count_of_the_poll_s_turns() {
    let counted: Vec<Option<u64>> = (0..8).map(|call| Some(1_000_000 + 3 * call)).collect();
    let double = serving(&[Some(true)]);
    assert_eq!(turned(&driven(&mut adapter(&double))), counted);

    let falling = serving(&[Some(true)]);
    falling.0.borrow_mut().turns = Some(|call| Some(if call == 4 { 2 } else { 3 * call }));
    let fell = turned(&driven(&mut adapter(&falling)));
    assert_eq!(fell, [0, 3, 6, 9, 2, 15, 18, 21].map(Some));
    assert!(!fell.is_sorted());

    let double = serving(&[Some(true)]);
    let kept = turned(&driven(&mut Unbound(adapter(&double))));
    assert_eq!(kept.len(), 8);
    assert!(
        kept.iter()
            .zip(&counted)
            .all(|(kept, counted)| kept != counted),
        "{kept:?}"
    );
}

/// The control of the whole path: the first steady GET of key 7, a key of the load, ends
/// `Failed`. The adapter hands it over as failed, so the steady rows hold one error beside 34
/// hits, and the tape's five misses get their five fills and five read-backs. A planted adapter
/// that hands that failed get over as a miss makes the driver fill and read back a sixth key:
/// its file fails the tape's count.
#[test]
fn a_planted_adapter_that_hands_a_failed_get_over_as_a_miss_fails_the_driver_s_count() {
    let failing = || {
        let double = serving(&[Some(true)]);
        let failed = Step::End((Outcome::Failed, Some(19), None, None));
        (double.0.borrow_mut().script).insert(7, [Step::Store, failed].into());
        double
    };
    let counts = |file: &str| {
        let steady = rows(file, "steady");
        let kinds = [
            ("get", "\"hit\""),
            ("get", "\"error\""),
            ("get", "\"miss\""),
            ("fill", "\"acked\""),
        ];
        let read_back = file.ends_with("\"read_back\":5}}\n");
        (
            kinds.map(|(op, outcome)| count(&steady, op, outcome)),
            read_back,
        )
    };
    let file = driven(&mut adapter(&failing()));
    assert_eq!(counts(&file), ([34, 1, 5, 5], true));
    let planted = driven(&mut Missed(adapter(&failing()), BTreeSet::new()));
    assert_eq!(counts(&planted), ([34, 0, 6, 6], false));
    assert!(planted.ends_with("\"read_back\":6}}\n"), "{planted}");
}

/// Under `load` a read-back that is no hit is the exercise's own end: the read-back of key 8,
/// the tape's first new key, misses, and the run ends at status 0 with the driver's sentence,
/// where `measure` ends at 1. A failed read-back leaves its opening ahead of the final failed
/// line in the samples file. The program prints the `statuses` lines of the load and of the
/// steady phase and none for the read-back, which opens no phase, none for the saturation,
/// which was not reached, and no digest of a file that did not close. The steady line holds
/// the phase's two failed fills, of keys 9 and 10, one under its wire status 5 and one under
/// `none`. Its header states the order's four digests, each of its own digits, each in its own
/// place. A program that printed an empty object, dropped a count, named a missing status
/// otherwise or stated one pair in the other's place fails.
#[test]
fn under_load_a_read_back_that_is_no_hit_ends_the_run_at_status_0() {
    let dir = scratch("load");
    for (load, status) in [(true, 0), (false, 1)] {
        let samples = dir.join(format!("samples-{status}"));
        let double = serving(&[Some(true)]);
        let missing = Step::End((Outcome::Missing, None, Some(0), None));
        let failed = |status| Step::End((Outcome::Failed, status, None, None));
        {
            let script = &mut double.0.borrow_mut().script;
            script.insert(8, [Step::Store, Step::Store, missing].into());
            script.insert(9, [Step::Store, failed(Some(5))].into());
            script.insert(10, [Step::Store, failed(None)].into());
        }
        let mut out = Vec::new();
        // Four digests of their own digits, so the header shows each in its own place.
        let mut order = ordered(load, &samples);
        order.patches = Patches {
            client: pair(DIGESTS[0], DIGESTS[1]),
            owner: Some(pair(DIGESTS[2], DIGESTS[3])),
        };
        let ended = ran(double, &order, &mut out);
        let said = "the run stopped in read_back at the GET of key 8: miss".to_owned();
        assert_eq!(ended, (status, Some(said)));
        let printed = "statuses load {}\nstatuses steady {\"none\":1,\"5\":1}\n";
        assert_eq!(String::from_utf8(out).as_deref(), Ok(printed));
        let file = fs::read_to_string(&samples).expect("the run created its samples file");
        let (client, owner) = (
            stated(DIGESTS[0], DIGESTS[1]),
            stated(DIGESTS[2], DIGESTS[3]),
        );
        let patches = format!("\"patches\":{{\"client\":{client},\"owner\":{owner}}}");
        let header = file.lines().next().expect("the header");
        assert!(header.contains(&patches), "{header}");
        let last: Vec<&str> = file.lines().rev().take(2).collect();
        let failed =
            "{\"failed\":{\"phase\":\"read_back\",\"key\":8,\"why\":\"miss\",\"offset\":null}}";
        assert_eq!(last[0], failed);
        assert!(
            last[1].starts_with("{\"phase\":\"read_back\",\"begin_us\":"),
            "{}",
            last[1]
        );
    }
    fs::remove_dir_all(&dir).expect("the case's directory");
}

/// An output that takes no byte.
struct Shut;

impl io::Write for Shut {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("shut"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Status 1 is every other end. Under `load` a read-back that is a hit of other bytes stays at
/// 1: the fill of key 8 is published and stores nothing, so its read-back is a complete get of
/// no byte, which differs from the key's content at offset 0. And a run whose lines the output
/// does not take ends at 1 with the output's word, though its samples file closed. A program
/// that ended every stop under `load` at 0, every stop of the read-back, or that dropped the
/// result of the lines' write, fails.
#[test]
fn under_load_another_stop_and_a_line_not_written_whole_each_end_at_status_1() {
    let dir = scratch("other");
    let samples = dir.join("samples");
    let double = serving(&[Some(true)]);
    let published = Step::End((Outcome::Published, None, Some(0), None));
    let empty = Step::End((Outcome::Complete, None, Some(0), None));
    (double.0.borrow_mut().script).insert(8, [Step::Store, published, empty].into());
    let ended = ran(double, &ordered(true, &samples), &mut Vec::new());
    let said = "the run stopped in read_back at the GET of key 8: differs at offset 0";
    assert_eq!(ended, (1, Some(said.to_owned())));
    fs::remove_file(&samples).expect("the run created its samples file");

    let ended = ran(serving(&[Some(true)]), &ordered(false, &samples), &mut Shut);
    let said = "a line is not written whole: shut".to_owned();
    assert_eq!(ended, (1, Some(said)));
    fs::remove_dir_all(&dir).expect("the case's directory");
}

/// The program's words: `measure` or `load`, the settings file, and two further words or
/// none, the owner's pair. The header states no pair for the owner where the words give none.
/// Words outside that form, a digest out of its form, a file that is not read and a count of
/// the adapter's slots under the plan's concurrency of 2, zero among them, are each refused
/// ahead of any start.
#[test]
fn the_words_name_the_run_and_the_owner_s_pair_and_a_fault_of_them_is_refused() {
    let dir = scratch("words");
    let path = |name: &str| dir.join(name).display().to_string();
    let (plan, tape, settings) = (path("plan"), path("tape"), path("settings"));
    fs::write(&plan, PLAN).expect("the plan's file");
    fs::write(&tape, TAPE).expect("the tape's file");
    let written = |slots: &'static str| {
        let lines = LINES.map(|(name, value)| match name {
            "plan" => (name, &plan[..]),
            "tape" => (name, &tape[..]),
            "adapter_slots" => (name, slots),
            _ => (name, value),
        });
        fs::write(&settings, text(&lines)).expect("the settings file");
    };
    let read = |words: &[&str]| {
        let words: Vec<OsString> = words.iter().map(OsString::from).collect();
        order(&words, pair(DIGESTS[0], DIGESTS[1]))
    };
    // The plan's concurrency is 2, and two slots hold it.
    written("2");
    let run = read(&["measure", &settings]).expect("the words of a run");
    assert!(!run.load && run.patches.owner.is_none());
    assert_eq!(run.settings.samples, Path::new("/run/samples"));
    let run = read(&["load", &settings, DIGESTS[2], DIGESTS[3]]).expect("the words of a run");
    assert!(run.load && run.patches.owner == Some(pair(DIGESTS[2], DIGESTS[3])));
    assert!(run.patches.client == pair(DIGESTS[0], DIGESTS[1]));
    let usage = |words: &[&str]| {
        let refused = read(words).err().unwrap_or_default();
        refused.starts_with("usage: kestrike-end-to-end measure SETTINGS")
    };
    assert!(usage(&[]) && usage(&["measure"]) && usage(&["dry", &settings]));
    assert!(usage(&["load", &settings, DIGESTS[2]]));
    assert!(usage(&[
        "load", &settings, DIGESTS[2], DIGESTS[3], DIGESTS[0]
    ]));
    let refused = |words: &[&str]| read(words).err();
    let digits = "install is not 64 lowercase hexadecimal digits".to_owned();
    assert_eq!(
        refused(&["measure", &settings, "abab", DIGESTS[3]]),
        Some(digits)
    );
    let absent = refused(&["measure", &path("absent")]).unwrap_or_default();
    assert!(absent.starts_with(&path("absent")), "{absent}");
    for slots in ["1", "0"] {
        written(slots);
        let under = format!("adapter_slots is {slots}, under the plan's concurrency of 2");
        assert_eq!(refused(&["measure", &settings]), Some(under));
    }
    fs::remove_dir_all(&dir).expect("the case's directory");
}
