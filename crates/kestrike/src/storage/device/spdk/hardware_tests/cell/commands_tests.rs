use std::collections::HashMap;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde_json::Value;

use super::channel::{Call, Replied, Reply, SOCKET};
use super::commands::{
    Seen, answering, blank, ceased, checked, custody_exit, custody_held, filled, host_time,
    patterned, peer, stated, stopped, unit_env,
};
use super::exercise::{Exercise, end_record, open_record, record_name, start_record};
use super::exercise_tests::base;
use super::ledger::{Book, Header, LEDGER};
use super::ops::{Op, Request};
use super::owner::{OpenRecord, Opened};
use super::owner_tests::Scratch;
use super::pattern::Pattern;
use super::rules::{Event, Opening, superseded};
use super::rules_tests::{KEYS, SEED, pattern};
use super::state;
use super::units::{Live, Stopped, Units};
use crate::bind::fixture::Live as Quiet;

struct Fake {
    live: Vec<String>,
    stopped: Vec<String>,
    lingering: u32,
}

impl Units for Fake {
    fn active(&mut self, _: &str) -> Result<Vec<Live>, String> {
        let shown = (self.live.iter())
            .map(|unit| Live {
                unit: unit.clone(),
                state: Some("active".to_owned()),
            })
            .collect();
        match self.lingering.checked_sub(1) {
            Some(left) => self.lingering = left,
            None => (self.live).retain(|unit| !self.stopped.contains(unit)),
        }
        Ok(shown)
    }

    fn stop(&mut self, unit: &str) -> Result<Stopped, String> {
        self.stopped.push(unit.to_owned());
        Ok(Stopped::Ended)
    }
}

fn vars(state: &std::path::Path) -> HashMap<String, String> {
    let pairs = [
        ("RUN", "made-run-1"),
        ("CYCLE", "4"),
        ("DEVICE", "/dev/nvme1n1"),
        ("BYTES", "1073741824"),
        ("STATE", state.to_str().unwrap()),
        ("LIMIT_S", "60"),
        ("WC_MANIFEST", "/etc/kestrike/wc.json"),
        ("WORKLOAD", "/etc/kestrike/workload.json"),
        ("SEED", "7"),
    ];
    (pairs.iter())
        .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), (*value).to_owned()))
        .collect()
}

/// `stated` refuses a mode-0750 state directory and a link to it, with the error prefixed `KESTRIKE_CELL_STATE: `.
#[test]
fn a_state_directory_outside_the_root_only_rule_is_refused() {
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, Permissions::from_mode(0o750)).unwrap();
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    for state in [&dir, &link] {
        let vars = vars(state);
        let read = stated(&|name| vars.get(name).cloned());
        assert!(
            read.as_ref()
                .is_err_and(|why| why.starts_with("KESTRIKE_CELL_STATE: ")),
            "{state:?}"
        );
    }
}

/// `ceased` measures the cleanup window from the call to `ceased`.
#[test]
fn a_failed_starts_cleanup_stops_its_own_unit_inside_a_window_of_its_own() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut units = Fake {
        live: vec!["made-run-1-4-1".to_owned(), "made-run-1-4-2".to_owned()],
        stopped: Vec::new(),
        lingering: 2,
    };
    let mut now = 500_000_000_u64;
    let mut clock = || {
        now += 1_000;
        Some(now)
    };
    assert_eq!(ceased(&mut units, &base, 2, &mut clock), Ok(()));
    assert_eq!(units.stopped, ["made-run-1-4-2"]);
    assert_eq!(units.live, ["made-run-1-4-1"]);
}

/// `ceased` returns an error naming the unit when the unit stays active past its window.
#[test]
fn a_unit_that_outlives_the_cleanup_window_is_reported() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut units = Fake {
        live: vec!["made-run-1-4-3".to_owned()],
        stopped: Vec::new(),
        lingering: u32::MAX,
    };
    let mut now = 0_u64;
    let mut clock = || {
        now += 30_000_000;
        Some(now)
    };
    let ceased = ceased(&mut units, &base, 3, &mut clock);
    assert!(ceased.is_err_and(|why| why.contains("made-run-1-4-3")));
}

fn successor(scratch: &Scratch, peer_run: &str, ledger_run: &str) -> Exercise {
    let own = base(scratch.path());
    let mut peer_base = own.clone();
    peer_base.run = peer_run.to_owned();
    let (open_dir, ledger_dir) = (scratch.path().join("open"), scratch.path().join("ledger"));
    std::fs::create_dir(&open_dir).unwrap();
    std::fs::create_dir(&ledger_dir).unwrap();
    let record = OpenRecord {
        open: Opened::Warm,
        reason_code: "Open".to_owned(),
        generation: Some(3),
        session: Some((3 << 32) + 2),
        owner_file: true,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    };
    let line = open_record(&peer_base, 1, &record);
    state::publish(&open_dir, "open", line.as_bytes()).unwrap();
    Book::create(&ledger_dir, &Header::new(ledger_run, own.cycle, 7, 12)).unwrap();
    Exercise {
        base: own,
        workload: "/etc/kestrike/workload.json".into(),
        seed: 7,
        keys: 12,
        event: Event::Successor,
        peer: Some((open_dir.join("open"), ledger_dir.join(LEDGER))),
    }
}

#[test]
fn a_peer_ledger_of_another_run_than_its_open_record_is_refused() {
    let scratch = Scratch::new();
    let matched = successor(&scratch, "peer-run", "peer-run");
    let (opening, ledger) = peer(&matched).unwrap().unwrap();
    assert_eq!(
        (opening.open, ledger.header.run.as_str()),
        (Opened::Warm, "peer-run")
    );
    let scratch = Scratch::new();
    let foreign = successor(&scratch, "peer-run", "other-run");
    assert!(peer(&foreign).is_err_and(|why| why.starts_with("KESTRIKE_CELL_PEER_LEDGER: ")));
    let scratch = Scratch::new();
    let mut missing = successor(&scratch, "peer-run", "peer-run");
    missing.peer.as_mut().unwrap().1 = scratch.path().join("absent");
    assert_eq!(
        peer(&missing).map(drop),
        Err("KESTRIKE_CELL_PEER_LEDGER is unreadable".to_owned())
    );
}

/// `blank` accepts an absent ledger and leaves it absent; an existing ledger must hold only the expected header.
#[test]
fn fill_refuses_a_foreign_or_written_ledger_as_input() {
    let _live = crate::bind::fixture::Live::enter();
    let scratch = Scratch::new();
    let own = Header::new("made-run-1", 4, 7, 12);
    assert_eq!(blank(scratch.path(), &own), Ok(()));
    assert!(!scratch.path().join(LEDGER).exists());
    drop(Book::create(scratch.path(), &own).unwrap());
    assert_eq!(blank(scratch.path(), &own), Ok(()));
    let foreign = Header::new("other-run", 4, 7, 12);
    assert!(blank(scratch.path(), &foreign).is_err());
    let (_, mut book) = Book::open(scratch.path(), &own).unwrap().unwrap();
    book.append(Op::Fill, 1, 1, (3 << 32) + 2).unwrap();
    drop(book);
    assert!(blank(scratch.path(), &own).is_err_and(|why| why.contains("holds acts")));
}

/// The owner unit preserves the starter's `base`, `workload`, `seed` and `keys` and reads `(event, peer)` as
/// `(Event::Plain, None)` even when the starter specifies `successor` and both peer paths.
#[test]
fn the_owner_unit_reads_the_starters_cycle_with_a_plain_event() {
    let scratch = Scratch::new();
    let mut starter = vars(scratch.path());
    for (name, value) in [
        ("KEYS", "12"),
        ("EVENT", "successor"),
        ("PEER_OPEN", "/var/lib/peer/cell-open.1"),
        ("PEER_LEDGER", "/var/lib/peer/cell-ledger"),
    ] {
        starter.insert(format!("KESTRIKE_CELL_{name}"), value.to_owned());
    }
    let started = Exercise::read(&|name| starter.get(name).cloned()).unwrap();
    let env: HashMap<String, String> = unit_env(&|name| starter.get(name).cloned(), 5)
        .into_iter()
        .collect();
    let owned = Exercise::read(&|name| env.get(name).cloned()).unwrap();
    assert_eq!(
        (&owned.base, &owned.workload, owned.seed, owned.keys),
        (&started.base, &started.workload, started.seed, started.keys)
    );
    assert_eq!((owned.event, &owned.peer), (Event::Plain, &None));
    assert_eq!(
        env.get("KESTRIKE_CELL_ORDINAL").map(String::as_str),
        Some("5")
    );
}

#[test]
fn stops_exit_is_one_wherever_the_release_refuses() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut clock = counting();
    for (live, freed, exit) in [
        (Vec::new(), true, 0),
        (Vec::new(), false, 1),
        (vec!["made-run-1-4-1".to_owned()], true, 1),
    ] {
        let mut units = Fake {
            live,
            stopped: Vec::new(),
            lingering: 0,
        };
        let mut asked = false;
        let release = |_| {
            asked = true;
            freed
        };
        assert_eq!(stopped(&base, &mut units, &mut clock, release), Ok(exit));
        assert!(asked);
    }
}

fn counting() -> impl FnMut() -> Option<u64> {
    let mut now = 0;
    move || {
        now += 1;
        Some(now)
    }
}

/// An owner killed between its attach and its open record leaves the custody mark of this boot: each `stop` behind it exits 1, `start`'s admission refuses, and the owner's proven stop clears the mark.
#[test]
fn a_custody_mark_of_this_boot_holds_stop_at_1_and_refuses_start() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let start = super::exercise::start_record(&base, 1, "b1", (1, None, None));
    let name = super::exercise::record_name("start", 1);
    super::state::publish(dir, &name, start.as_bytes()).unwrap();
    let exit = super::units::stop_exit(dir, &base, false).unwrap();
    assert_eq!(
        exit, 0,
        "no start left an open record and stop ended no unit"
    );
    assert_eq!(custody_exit(exit, dir, Some("b1"), true), 0);
    super::measure::custody_begun(dir, "b1", true).unwrap();
    for run in 0..2 {
        assert_eq!(custody_exit(exit, dir, Some("b1"), true), 1, "stop {run}");
    }
    let refused = super::measure::marked(dir, "b1").unwrap_err();
    assert!(refused.contains("reboot the host"), "{refused}");
    let ended = Ok(((), super::measure::Stopped::Clean));
    super::measure::custody_ended(dir, "b1", true, ended).unwrap();
    assert!(!custody_held(dir, Some("b1")));
    assert_eq!(custody_exit(exit, dir, Some("b1"), true), 0);
    assert!(custody_held(dir, None), "an unknown boot holds stop at 1");
}

/// On a host with an IOMMU, `stop` exits 0 for both known and unknown boot IDs when the owner dies between attach and publication of its open record.
#[test]
fn an_owner_killed_ahead_of_its_open_record_on_a_host_with_an_iommu_reads_stop_0() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let start = super::exercise::start_record(&base, 1, "b1", (1, None, None));
    let name = super::exercise::record_name("start", 1);
    super::state::publish(dir, &name, start.as_bytes()).unwrap();
    super::measure::custody_begun(dir, "b1", false).unwrap();
    assert!(super::measure::marked(dir, "b1").is_ok(), "no mark stands");
    let exit = super::units::stop_exit(dir, &base, false).unwrap();
    for boot in [Some("b1"), None] {
        assert_eq!(custody_exit(exit, dir, boot, false), 0, "{boot:?}");
    }
}

#[test]
fn answering_reads_an_owner_only_where_one_listens_on_the_socket() {
    let _quiet = Quiet::enter();
    let scratch = Scratch::new();
    let dir = scratch.path();
    assert_eq!(answering(dir), Ok(false), "no socket");
    let listener = std::os::unix::net::UnixListener::bind(dir.join(SOCKET)).unwrap();
    assert_eq!(answering(dir), Ok(true));
    drop(listener);
    assert_eq!(answering(dir), Ok(false), "a socket no owner listens on");
}

const OWN: u64 = (3 << 32) + 2;

/// `Mem` models the owner for session `OWN`. A key's stored version and `pattern` determine its hit payload.
struct Mem {
    pattern: Pattern,
    held: HashMap<u64, u64>,
    asked: usize,
    granted: usize,
}

impl Mem {
    fn new() -> Self {
        Self {
            pattern: pattern(),
            held: HashMap::new(),
            asked: 0,
            granted: usize::MAX,
        }
    }
}

impl Call for &mut Mem {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.asked += 1;
        let (key, version) = (request.key, request.version);
        let replied = match request.op {
            _ if self.asked > self.granted => Replied::Refused,
            Op::Fill => {
                self.held.insert(key, version);
                Replied::Acked
            }
            Op::Invalidate => {
                self.held.remove(&key);
                Replied::Acked
            }
            Op::Get if request.class != self.pattern.class(key) => Replied::Error,
            Op::Get => match self.held.get(&key) {
                Some(&version) => Replied::Hit {
                    version,
                    bytes: self.pattern.content(key, version),
                    at_us: Some(2_000_000),
                },
                None => Replied::Miss,
            },
        };
        Ok(Reply {
            session: OWN,
            replied,
        })
    }
}

fn opened(open: Opened) -> OpenRecord {
    let warm = open == Opened::Warm;
    OpenRecord {
        open,
        reason_code: if warm {
            "Open".to_owned()
        } else {
            superseded()
        },
        generation: warm.then_some(OWN >> 32),
        session: warm.then_some(OWN),
        owner_file: warm,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    }
}

/// `Cell` fixes a single start at 1 s on boot `b1`; each test chooses its `Opened` value.
struct Cell {
    _scratch: Scratch,
    exercise: Exercise,
    _quiet: Quiet,
}

impl Cell {
    fn new(open: Opened) -> Self {
        let (quiet, scratch) = (Quiet::enter(), Scratch::new());
        let dir = scratch.path().join("state");
        std::fs::create_dir(&dir).unwrap();
        let mut base = base(&dir);
        base.bytes = 1 << 30;
        let identity = super::record::identity(&base, "vol0simulated", "nvme1n1");
        state::publish(&dir, super::record::IDENTITY, identity.as_bytes()).unwrap();
        let start = start_record(&base, 1, "b1", (1_000_000, None, None));
        state::publish(&dir, &record_name("start", 1), start.as_bytes()).unwrap();
        let open = open_record(&base, 1, &opened(open));
        state::publish(&dir, &record_name("open", 1), open.as_bytes()).unwrap();
        let workload = scratch.path().join("workload.json");
        std::fs::write(&workload, include_str!("fixtures/workload.json")).unwrap();
        let exercise = Exercise {
            base,
            workload,
            seed: SEED,
            keys: KEYS,
            event: Event::Plain,
            peer: None,
        };
        Self {
            _scratch: scratch,
            exercise,
            _quiet: quiet,
        }
    }

    fn dir(&self) -> &Path {
        &self.exercise.base.state
    }

    fn fill(&self, mem: &mut Mem) -> i32 {
        filled(&self.exercise, |_: &Exercise, _: &Pattern, _: &Opening| {
            Ok::<_, String>(mem)
        })
    }

    /// `checked` may probe the socket only when `opened()` returns `Opened::Refused`.
    fn check(&self, seen: &Seen, mem: Option<&mut Mem>) -> (i32, String) {
        let (warm, answers) = (self.opened() != Opened::Refused, mem.is_some());
        let listening = |_: &Path| -> Result<bool, String> {
            assert!(!warm, "check probed the socket behind a warm or cold open");
            Ok(answers)
        };
        let connect = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
            mem.ok_or_else(|| "no owner answers".to_owned())
        };
        let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
        let exit = checked(
            &self.exercise,
            seen,
            (listening, connect),
            &mut clock,
            &mut out,
        );
        (exit, String::from_utf8(out).unwrap())
    }

    fn opened(&self) -> Opened {
        let line = state::read(self.dir(), &record_name("open", 1));
        Opening::parse(&line.unwrap().unwrap()).unwrap().open
    }
}

fn seen(boot: &str, host_time: bool) -> Seen {
    Seen {
        boot: Some(boot.to_owned()),
        host_time,
    }
}

fn tagged(out: &str, tag: &str) -> Option<Value> {
    let prefix = format!("{tag} ");
    let line = out.lines().find_map(|line| line.strip_prefix(&prefix))?;
    Some(serde_json::from_str(line).unwrap())
}

/// For a warm open, check reports first_hit_ms from the host monotonic clock only when the observed boot ID matches the start record and check reads the host's time namespace; otherwise first_hit_ms is null and CLOCK reads source none.
#[test]
fn fill_then_check_of_a_warm_owner_exit_0_and_time_only_on_the_hosts_clock() {
    let cell = Cell::new(Opened::Warm);
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0);
    let (ledger, _) = Book::open(cell.dir(), &cell.exercise.header())
        .unwrap()
        .unwrap();
    assert_eq!(ledger.lines.len(), pattern().acts().len());
    assert_eq!(
        patterned(&cell.exercise).map(|(_, standing)| standing),
        Ok(true)
    );
    for (seen, source, first_hit_ms) in [
        (seen("b1", true), "monotonic", Value::from(1_000)),
        (seen("b1", false), "none", Value::Null),
        (seen("b2", true), "none", Value::Null),
    ] {
        let (exit, out) = cell.check(&seen, Some(&mut mem));
        assert_eq!(exit, 0, "{out}");
        let result = tagged(&out, "RESULT").unwrap();
        assert_eq!(
            (&result["ok"], &result["reason_code"]),
            (&Value::Bool(true), &Value::from("Open"))
        );
        assert_eq!(result["first_hit_ms"], first_hit_ms, "{source}");
        assert_eq!(tagged(&out, "CLOCK").unwrap()["source"], source);
    }
}

/// An end record makes check and fill exit 1 before socket access.
#[test]
fn check_and_fill_behind_an_ended_owner_exit_1_without_reaching_the_socket() {
    let cell = Cell::new(Opened::Warm);
    let end = end_record(1, super::exercise::Ended::Clean);
    state::publish(cell.dir(), &record_name("end", 1), end.as_bytes()).unwrap();
    let refused = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        panic!("a command connected behind an ended owner")
    };
    let probed = |_: &Path| -> Result<bool, String> { panic!("check probed the socket") };
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let seen = seen("b1", true);
    let exit = checked(
        &cell.exercise,
        &seen,
        (probed, refused),
        &mut clock,
        &mut out,
    );
    assert_eq!((exit, out.as_slice()), (1, &b""[..]));
    assert_eq!(filled(&cell.exercise, refused), 1);
}

/// On a refused open, fill exits 1 before socket access; check exits 0 and reports open="refused" and reason_code="check:open" in RESULT.
#[test]
fn a_refused_open_gives_fill_1_and_check_a_result_where_no_owner_listens() {
    let cell = Cell::new(Opened::Refused);
    let refused = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        panic!("fill connected behind a refused open")
    };
    assert_eq!(filled(&cell.exercise, refused), 1);
    let (exit, out) = cell.check(&seen("b1", true), None);
    assert_eq!(exit, 0, "{out}");
    let result = tagged(&out, "RESULT").unwrap();
    assert_eq!(
        (&result["open"], &result["reason_code"]),
        (&Value::from("refused"), &Value::from("check:open"))
    );
}

/// A fill interrupted at its first act still records the weights. On a mismatch, the next fill exits 2 before its first request. After a complete fill, check exits 2 on a mismatch before its first read, with empty output.
#[test]
fn fill_and_check_of_other_weights_than_the_pattern_record_exit_2() {
    let weights = include_str!("fixtures/workload.json").replace("[1, 3]", "[3, 1]");
    let cut = Cell::new(Opened::Warm);
    assert_eq!(
        cut.fill(&mut Mem {
            granted: 0,
            ..Mem::new()
        }),
        1
    );
    std::fs::write(&cut.exercise.workload, &weights).unwrap();
    let mut mem = Mem::new();
    assert_eq!(cut.fill(&mut mem), 2);
    assert_eq!(mem.asked, 0);
    let whole = Cell::new(Opened::Warm);
    assert_eq!(whole.fill(&mut mem), 0);
    std::fs::write(&whole.exercise.workload, &weights).unwrap();
    let asked = mem.asked;
    let (exit, out) = whole.check(&seen("b1", true), Some(&mut mem));
    assert_eq!((exit, out.as_str(), mem.asked), (2, "", asked));
}

const PEER: u64 = (5 << 32) + 2;

fn succeeding(cell: &mut Cell, header: &Header, fills: &[(u64, u64)]) {
    let root = cell.exercise.workload.parent().unwrap().to_owned();
    let (open_dir, ledger_dir) = (root.join("peer-open"), root.join("peer-ledger"));
    std::fs::create_dir(&open_dir).unwrap();
    std::fs::create_dir(&ledger_dir).unwrap();
    let mut peer_base = cell.exercise.base.clone();
    (peer_base.run, peer_base.cycle) = ("peer-run".to_owned(), 9);
    let record = OpenRecord {
        generation: Some(PEER >> 32),
        session: Some(PEER),
        ..opened(Opened::Warm)
    };
    let line = open_record(&peer_base, 1, &record);
    state::publish(&open_dir, "open", line.as_bytes()).unwrap();
    let mut book = Book::create(&ledger_dir, header).unwrap();
    for &(key, version) in fills {
        book.append(Op::Fill, key, version, PEER).unwrap();
    }
    cell.exercise.event = Event::Successor;
    cell.exercise.peer = Some((open_dir.join("open"), ledger_dir.join(LEDGER)));
}

/// `check` validates the peer pair before creating the local ledger. A run mismatch or an out-of-pattern fill yields exit 2 and empty output. After a successful local fill with a matching pair, `check` reports `reason_code` `check:6`.
#[test]
fn a_refused_peer_pair_exits_2_before_the_local_ledger_and_a_matched_pair_reads_check_6() {
    let matched = Header::new("peer-run", 9, SEED, KEYS);
    let foreign = Header::new("other-run", 9, SEED, KEYS);
    for (header, fills) in [(&foreign, &[][..]), (&matched, &[(5, 1)][..])] {
        let mut cell = Cell::new(Opened::Warm);
        succeeding(&mut cell, header, fills);
        let mut mem = Mem::new();
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0), "{header:?}");
        assert!(!cell.dir().join(LEDGER).exists(), "{header:?}");
    }
    let mut cell = Cell::new(Opened::Warm);
    succeeding(&mut cell, &matched, &[(0, 1)]);
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0);
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 0, "{out}");
    assert_eq!(tagged(&out, "RESULT").unwrap()["reason_code"], "check:6");
}

/// `peer` validates the ledger against the open record's run and cycle. It reads through the final line feed even when the ledger exceeds `state::TEXT_LIMIT`, and names `KESTRIKE_CELL_PEER_OPEN` for an absent open record.
#[test]
fn the_peer_reader_takes_the_cycle_of_the_peer_open_record_and_reads_a_long_ledger() {
    let mut cell = Cell::new(Opened::Warm);
    succeeding(&mut cell, &Header::new("peer-run", 4, SEED, KEYS), &[]);
    let refused = peer(&cell.exercise).unwrap_err();
    assert!(
        refused.starts_with("KESTRIKE_CELL_PEER_LEDGER: "),
        "{refused}"
    );
    let header = Header::new("peer-run", 9, SEED, KEYS);
    let mut text = format!("{}\n", serde_json::json!(header)).into_bytes();
    let rows = 16_000;
    for seq in 0..rows {
        let line = super::ledger::Line {
            seq,
            op: Op::Fill,
            key: seq % KEYS,
            version: 1,
            session: PEER,
        };
        text.extend(format!("{}\n", serde_json::json!(line)).bytes());
    }
    text.extend([b'{', 0xff, 0xfe]);
    assert!(text.len() > state::TEXT_LIMIT);
    let (_, ledger_path) = cell.exercise.peer.clone().unwrap();
    std::fs::write(&ledger_path, &text).unwrap();
    let (opening, ledger) = peer(&cell.exercise).unwrap().unwrap();
    assert_eq!(
        (opening.cycle, ledger.header, ledger.lines.len()),
        (9, header, rows as usize)
    );
    cell.exercise.peer.as_mut().unwrap().0 = ledger_path.with_file_name("absent");
    assert_eq!(
        peer(&cell.exercise).map(drop),
        Err("KESTRIKE_CELL_PEER_OPEN is unreadable".to_owned())
    );
}

#[test]
fn host_time_holds_for_the_initial_time_namespace_alone() {
    let scratch = Scratch::new();
    assert!(host_time(&scratch.path().join("absent")));
    let other = scratch.path().join("time");
    std::fs::write(&other, b"").unwrap();
    assert!(!host_time(&other));
}
