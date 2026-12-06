use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::fis_controller::{Failure, Stopped};
use kestrike_tools::host_stop::{Disk, Interrupted, Signal};
use kestrike_tools::json::Value;

use crate::fis_support::delivered;
use crate::fis_support::episode::{Scene, describes, volume};
use crate::pre_push_checks::push::executable;

/// `started` returns the process id the stand-in `git` wrote, once its line is whole: the decimal
/// digits of a process id with no leading zero and a line feed, read through a reader that takes a
/// regular file of a marker's length and waits on no other kind of entry. Any other content reads
/// as no id.
fn started(pid: &Path) -> Option<String> {
    let written = crate::process_support::marker(pid).ok()?;
    let digits = std::str::from_utf8(written.strip_suffix(b"\n")?).ok()?;
    let canonical = !digits.starts_with('0') && digits.bytes().all(|byte| byte.is_ascii_digit());
    (canonical && digits.parse::<libc::pid_t>().is_ok()).then(|| digits.to_owned())
}

/// The stand-in `git`, which stands in the scene's `bin` directory and names its three files in the
/// scene's directory through its own path: it writes its process ID, polls for the release file with
/// at most 600 sleeps of 0.1 seconds each, then prints a revision.
const GIT: &str = r#"#!/bin/sh
scene="${0%/*}/.."
printf '%s\n' "$$" > "$scene/git.pid"
turn=0
while [ ! -e "$scene/git.release" ] && [ "$turn" -lt 600 ]; do
  /usr/bin/sleep 0.1
  turn=$((turn + 1))
done
printf 'ended\n' > "$scene/git.ended"
echo abc123
"#;

/// The first arm never releases the stand-in `git`: a run that reads no signal waits out the
/// stand-in's minute of polls, takes its revision and fails the arm.
#[test]
fn a_signal_recorded_while_git_reads_the_revision_ends_the_run_with_git_killed_and_reaped() {
    for signalled in [true, false] {
        // The scene's path holds a single quote; the stand-in reaches its files through its own
        // path.
        let mut scene = Scene::new("launch's-signal", "fis-read-latency");
        scene.replies(vec![describes(&volume(&[]))]);
        scene.case();
        let store = delivered();
        scene.signals = Some(store);
        let git = scene.path("bin").join("git");
        fs::remove_file(&git).expect("the scene's git is unlinked");
        let (pid, release) = (scene.path("git.pid"), scene.path("git.release"));
        let natural = scene.path("git.ended");
        executable(&git, GIT);
        let helper = {
            let (pid, release) = (pid.clone(), release.clone());
            thread::spawn(move || {
                let end = Instant::now() + Duration::from_secs(30);
                let child = loop {
                    if let Some(child) = started(&pid) {
                        break child;
                    }
                    assert!(Instant::now() < end, "the stand-in git started");
                    thread::sleep(Duration::from_millis(5));
                };
                if signalled {
                    store.deliver(Signal::Terminate);
                } else {
                    fs::write(&release, b"").expect("the release file is written");
                }
                child
            })
        };
        let ran = scene.run_over(&Disk);
        let child = helper.join().expect("the helper returns");
        let starts = scene.plane.starts.log.len();
        if signalled {
            let raised = Failure::Interrupted(Interrupted(Signal::Terminate));
            assert_eq!(ran.stopped, Some(Stopped::Failed(raised)));
            assert_eq!(store.stored(), None, "the run took the signal once");
            assert!(!ran.started && starts == 0, "no case starts: {starts}");
            assert_eq!(ran.launch_identity, None);
            assert!(!natural.exists(), "git was killed before its own end");
            assert!(
                !PathBuf::from("/proc").join(&child).exists(),
                "git {child} is reaped: an unreaped child keeps its process record"
            );
        } else {
            assert_eq!(starts, 1, "the control starts its case: {:?}", ran.stopped);
            assert!(natural.exists(), "the released git reaches its own end");
            let Some(Value::Object(identity)) = &ran.launch_identity else {
                panic!("the control holds a launch identity: {ran:?}");
            };
            assert_eq!(
                identity.get("revision"),
                Some(&Value::String("abc123".into()))
            );
        }
    }
}
