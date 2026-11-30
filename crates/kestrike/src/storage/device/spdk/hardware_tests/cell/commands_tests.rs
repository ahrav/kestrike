use std::collections::HashMap;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;

use super::commands::{ceased, peer, stated};
use super::exercise::{Exercise, open_record};
use super::exercise_tests::base;
use super::ledger::{Book, Header, LEDGER};
use super::owner::{OpenRecord, Opened};
use super::owner_tests::Scratch;
use super::rules::Event;
use super::state;
use super::units::Units;

struct Fake {
    live: Vec<String>,
    stopped: Vec<String>,
    lingering: u32,
}

impl Units for Fake {
    fn active(&mut self, _: &str) -> Result<Vec<String>, String> {
        let shown = self.live.clone();
        match self.lingering.checked_sub(1) {
            Some(left) => self.lingering = left,
            None => (self.live).retain(|unit| !self.stopped.contains(unit)),
        }
        Ok(shown)
    }

    fn run(&mut self, _: &[String]) -> Result<(), String> {
        Ok(())
    }

    fn stop(&mut self, unit: &str) -> Result<(), String> {
        self.stopped.push(unit.to_owned());
        Ok(())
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
        session: Some(7),
        owner_file: true,
        fallback: false,
        unproven: false,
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
