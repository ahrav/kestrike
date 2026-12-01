use std::collections::HashMap;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;

use super::channel::SOCKET;
use super::commands::{
    answering, blank, ceased, custody_exit, custody_held, peer, stated, stopped, unit_env,
};
use super::exercise::{Exercise, open_record};
use super::exercise_tests::base;
use super::ledger::{Book, Header, LEDGER};
use super::ops::Op;
use super::owner::{OpenRecord, Opened};
use super::owner_tests::Scratch;
use super::rules::Event;
use super::state;
use super::units::{Live, Stopped, Units};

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
    let scratch = Scratch::new();
    let dir = scratch.path();
    assert_eq!(answering(dir), Ok(false), "no socket");
    let listener = std::os::unix::net::UnixListener::bind(dir.join(SOCKET)).unwrap();
    assert_eq!(answering(dir), Ok(true));
    drop(listener);
    assert_eq!(answering(dir), Ok(false), "a socket no owner listens on");
}
