//! A lock-holding process acknowledges a challenge after SIGTERM. The test releases it cooperatively.

use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

use super::super::inputs::Base;
use super::super::measure::clock_us;
use super::super::units::{self, Live, Runner, Stopped, Systemd, Units};
use super::{Cell, Opened, OwnerLock, held_id, lifecycle, seen, state_scratch, stop_run, stopped};

const ROOT: &str = "KESTRIKE_CELL_CASE_STOP_LIMIT";
const CASE: &str = concat!(
    "storage::device::spdk::hardware_tests::cell::commands_tests::stop_limit::",
    "a_surviving_owner_refuses_restart_and_handback_and_remains_the_target_of_check"
);
const LIMIT: u64 = 4;
const TICK: Duration = Duration::from_millis(10);

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(TICK);
    }
}

fn owner(dir: &Path) {
    use crate::net::serving::Serving;
    let _serving = Serving::start(Duration::MAX);
    let _lock = OwnerLock::acquire(dir).unwrap();
    let pid = std::process::id().to_string();
    fs::write(dir.join("ready.new"), &pid).unwrap();
    fs::rename(dir.join("ready.new"), dir.join("ready")).unwrap();
    let began = Instant::now();
    while dir.is_dir() && !dir.join("finish").exists() && began.elapsed() < Duration::from_secs(60)
    {
        if Serving::requested() && dir.join("challenge").exists() && !dir.join("answered").exists()
        {
            fs::write(dir.join("answered"), &pid).unwrap();
        }
        std::thread::sleep(TICK);
    }
    if dir.join("finish").exists() {
        fs::write(dir.join("finished"), pid).unwrap();
    }
}

fn survived(base: &Base, units: &mut impl Units) {
    let dir = &base.state;
    until("the owner holds its lock", || dir.join("ready").is_file());
    let pid = fs::read_to_string(dir.join("ready")).unwrap();
    let unit = units::unit_name(base, 1);
    let cycle = lifecycle(dir).unwrap();
    let began = Instant::now();
    let why = stopped(base, held_id(dir), units, &mut clock_us, |_| {
        panic!("released a live owner")
    })
    .expect_err("the stop job did not end the owner");
    let elapsed = began.elapsed();
    assert!(
        (Duration::from_secs(2)..Duration::from_secs(LIMIT)).contains(&elapsed),
        "{elapsed:?}: {why}"
    );
    assert!(
        why.contains(&unit)
            && why.contains("the owner did not end")
            && why.contains("stop sent no kill"),
        "{why}"
    );
    drop(cycle);
    fs::write(dir.join("challenge"), []).unwrap();
    until("the same process answered after stop returned", || {
        fs::read_to_string(dir.join("answered")).is_ok_and(|answer| answer == pid)
    });
    let binder =
        super::super::binding::Binder::new(super::super::binding::Host::system(), dir.clone());
    let (step, record, lock) = super::super::commands::settle_under(dir, "fixture", None, &binder);
    assert_eq!(
        step,
        super::Settle::Refuse("the owner lock: WouldBlock".into()),
        "release admission"
    );
    assert!(record.is_none() && lock.is_none());
    assert!(
        matches!(units.active(&units::prefix(base), u64::MAX).unwrap().as_slice(), [live] if live.unit == unit && live.state.as_deref() == Some("deactivating"))
    );
    let cycle = lifecycle(dir).unwrap();
    assert_eq!(
        super::super::commands::idle_with_room(cycle, units, base).unwrap_err(),
        2,
        "start"
    );
    let dir = fs::File::open(dir).unwrap();
    let began = Instant::now();
    let exit = stop_run(
        base,
        &dir,
        units,
        &mut clock_us,
        || Ok(|_: &str, _: u64| panic!("a second stop released the device")),
        (None, false),
    );
    assert_eq!(exit, 1, "a later explicit stop");
    assert!(began.elapsed() < Duration::from_secs(LIMIT));
    assert!(!base.state.join("cell-end.1").exists());
}

/// The stand-in manager returns a timed-out job and reports the PID of its own, unreaped child.
struct Local<'a> {
    main: &'a mut Child,
    unit: String,
    requests: u32,
}

impl Units for Local<'_> {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        assert!(self.main.try_wait().unwrap().is_none());
        Ok(vec![Live {
            unit: self.unit.clone(),
            named: true,
            state: Some(
                if self.requests == 0 {
                    "active"
                } else {
                    "deactivating"
                }
                .into(),
            ),
        }])
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        let service = format!("{unit}.service");
        units::stop_unit(unit, |words, listing| {
            if !listing {
                assert_eq!(words, ["stop", "--", &service]);
                if self.requests == 0 {
                    assert!(self.main.try_wait().unwrap().is_none());
                    let pid = libc::pid_t::try_from(self.main.id()).unwrap();
                    // SAFETY: The child is unreaped and only this manager waits for it, so the PID still names it.
                    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
                }
                self.requests += 1;
                std::thread::sleep(Duration::from_secs(2));
                Ok((ExitStatus::from_raw(1 << 8), String::new()))
            } else {
                assert_eq!(
                    words,
                    ["show", "--property=MainPID", "--value", "--", &service]
                );
                assert!(self.main.try_wait().unwrap().is_none());
                Ok((ExitStatus::from_raw(0), format!("{}\n", self.main.id())))
            }
        })
    }
}

#[test]
fn a_surviving_owner_refuses_restart_and_handback_and_remains_the_target_of_check() {
    if let Some(dir) = std::env::var_os(ROOT) {
        owner(Path::new(&dir));
        return;
    }
    if let Some(manager) = std::env::var_os("KESTRIKE_CELL_CASE_STOP_MANAGER") {
        assert_eq!(manager, "system");
        system_manager();
        super::super::said::written(&"STOP-LIMIT: the system manager left the owner running");
        return;
    }
    super::super::tools::children_awaited().unwrap();
    let mut cell = Cell::beside(Opened::Warm);
    cell.exercise.base.limit_s = LIMIT;
    cell.pattern_published();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", CASE, "--test-threads=1", "--nocapture"])
        .env(ROOT, cell.dir());
    command
        .stdin(std::process::Stdio::null())
        .stderr(super::super::said::child_error());
    let mut main = super::super::binding::spawned(
        &mut super::super::binding::spawn_quiet(),
        command.stdout(std::process::Stdio::null()),
    )
    .unwrap();
    let mut local = Local {
        main: &mut main,
        unit: units::unit_name(&cell.exercise.base, 1),
        requests: 0,
    };
    let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        survived(&cell.exercise.base, &mut local);
        assert_eq!(local.requests, 2, "one request per explicit stop");
        let (exit, out) = cell.check(&seen("b1", true), None);
        assert_eq!(
            (exit, out.as_str(), cell.connects.get()),
            (1, "", 1),
            "check asks the unresponsive owner"
        );
    }));
    fs::write(cell.dir().join("finish"), []).unwrap();
    until("the fixture exited normally, not by signal 9", || {
        main.try_wait().unwrap().is_some_and(|status| {
            assert!(status.success(), "{status}");
            true
        })
    });
    if let Err(failure) = checked {
        std::panic::resume_unwind(failure);
    }
}

fn system_manager() {
    assert_eq!(super::euid(), 0, "run as root on the host");
    assert_eq!(
        super::super::binding::Host::system()
            .in_initial_pid_namespace()
            .ok(),
        Some(true),
        "run in the host PID namespace"
    );
    let scratch = state_scratch();
    let dir = scratch.path();
    let mut base = super::base(dir);
    base.run = format!(
        "kestrike-stop-{}",
        dir.file_name().unwrap().to_str().unwrap()
    );
    base.limit_s = LIMIT;
    let identity = super::super::record::identity(&base, "fixture", "fixture");
    super::state::publish(
        &scratch.anchored(),
        super::super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    let (dev, ino) = held_id(dir);
    let env = [
        (ROOT.into(), dir.to_str().unwrap().into()),
        ("KESTRIKE_CELL_STATE_ID".into(), format!("{dev}:{ino}")),
    ];
    let executable = std::env::current_exe().unwrap();
    let mut words = units::cased_words(
        &units::unit_name(&base, 1),
        LIMIT,
        (&env, &[]),
        executable.to_str().unwrap(),
        (CASE, super::super::subcommands::Started::Case),
    )
    .unwrap();
    // The fixture runs in the ordinary suite. The unit options stay as submitted; only its libtest filter differs.
    words.retain(|word| word != "--ignored");
    let mut manager = Systemd::new(LIMIT);
    manager.run(&words).unwrap();
    survived(&base, &mut manager);
    fs::write(dir.join("finish"), []).unwrap();
    until("the service ended without a cleanup signal", || {
        manager
            .active(&units::prefix(&base), u64::MAX)
            .unwrap()
            .is_empty()
    });
    assert_eq!(
        fs::read(dir.join("finished")).unwrap(),
        fs::read(dir.join("ready")).unwrap()
    );
}
