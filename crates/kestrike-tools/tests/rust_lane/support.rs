use std::ffi::OsStr;
use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use super::{Lane, led_by, removed, scanned};
use crate::process_support::Stat;

/// A child the case holds unreaped. Its drop kills and reaps the child, so a case that fails an
/// assertion leaves no sleeper running.
struct Held(Child);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `sleeper` starts `/usr/bin/sleep 30` through `/usr/bin/setsid` under `lane`'s environment and
/// returns it once [`scanned`] lists its id, its process group is its own id and its command name
/// is `sleep`. A process inside `execve` can briefly show an empty `environ`, so `sleeper` waits
/// until `sleep` has replaced the process image of `setsid` in its own session.
fn sleeper(lane: &Lane) -> Held {
    let mut command = lane.command("/usr/bin/setsid");
    command
        .args(["/usr/bin/sleep", "30"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let held = Held(command.spawn().expect("the sleeper starts"));
    let pid = libc::pid_t::try_from(held.0.id()).expect("a process id fits pid_t");
    let begun = Instant::now();
    let settled = || {
        let led = Stat::read(pid)
            .ok()
            .flatten()
            .is_some_and(|stat| stat.group == pid);
        let name = fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
        led && name == "sleep\n" && scanned(lane.marker()).expect("/proc lists").contains(&pid)
    };
    while !settled() {
        assert!(
            begun.elapsed() < Duration::from_secs(10),
            "the scan lists {pid}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    held
}

/// The control is a sleeper under a second [`Lane`]'s marker, which outlives the first `Lane`'s
/// drop.
#[test]
fn a_dropped_lane_kills_a_process_of_its_marker_in_a_session_of_its_own() {
    let lane = Lane::new();
    let control = Lane::new();
    let mut marked = sleeper(&lane);
    let mut other = sleeper(&control);
    drop(lane);
    let status = marked.0.wait().expect("the sleeper is reaped");
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    let polled = other.0.try_wait().expect("the control is polled");
    assert!(polled.is_none(), "the control ended: {polled:?}");
    drop(other);
    drop(control);
}

#[test]
fn removed_holds_for_the_stub_controls_exported_functions_and_target_runners() {
    for (name, held) in [
        ("STUB_EXIT", true),
        ("STUB_ENV_DUMP", true),
        ("BASH_FUNC_cargo%%", true),
        ("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER", true),
        ("CARGO_TARGET__RUNNER", false),
        ("CARGO_TARGET_DIR", false),
        ("XCARGO_TARGET_X_RUNNER", false),
        ("STUB", false),
        ("PATH", false),
    ] {
        assert_eq!(removed(OsStr::new(name)), held, "{name}");
    }
}

#[test]
fn a_lane_command_sets_the_scratch_paths_and_the_marker_and_removes_the_fixed_names() {
    let lane = Lane::new();
    let command = lane.command("bash");
    let envs: Vec<(&OsStr, Option<&OsStr>)> = command.get_envs().collect();
    let value = |name: &str| {
        envs.iter()
            .find(|(key, _)| *key == OsStr::new(name))
            .map(|(_, value)| *value)
    };
    for name in [
        "WEAKEN_BUILD_RECORD",
        "BASH_ENV",
        "PYTHONPYCACHEPREFIX",
        "COPY_PID",
    ] {
        assert_eq!(value(name), Some(None), "{name}");
    }
    let marker = OsStr::new(lane.marker());
    assert_eq!(value("RUNNER_TRACKING_ID"), Some(Some(marker)));
    let one = OsStr::new("1");
    assert_eq!(value("PYTHONDONTWRITEBYTECODE"), Some(Some(one)));
    for (name, file) in [
        ("EVIDENCE", "evidence"),
        ("GITHUB_STEP_SUMMARY", "summary.md"),
        ("STUB_PIDS", "pids"),
        ("SPDK_PKG_CONFIG_PATH", "pkgconfig"),
    ] {
        let path = lane.path(file);
        assert_eq!(value(name), Some(Some(path.as_os_str())), "{name}");
    }
}

#[test]
fn led_by_refuses_a_directory_whose_name_holds_a_colon() {
    let led = led_by(Path::new("/scratch/bin"));
    assert!(led.as_encoded_bytes().starts_with(b"/scratch/bin:"));
    let refused = std::panic::catch_unwind(|| led_by(Path::new("/scratch:bin")));
    assert!(refused.is_err());
}

#[test]
fn scanned_refuses_an_empty_marker_and_lists_no_process_for_an_unused_one() {
    let empty = scanned("").expect_err("an empty marker is refused");
    assert_eq!(empty.kind(), std::io::ErrorKind::InvalidInput);
    let lane = Lane::new();
    assert_eq!(scanned(lane.marker()).expect("/proc lists"), Vec::new());
}
