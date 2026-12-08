//! Signal recorders outside the leader's session: one in a process group of its own and one in the
//! case's own group. Each traps the signals listed in `RECORDER`, writes each trapped signal's name
//! to its log, and ends at the end of its standard input, which the case holds.

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::bounded_start::Ended;

use super::support::{PATIENCE, Scratch, started};
use crate::process_support::{Pinned, marker};

const RECORDER: &str = r#"for signal in HUP INT QUIT TERM USR1 USR2 ALRM PIPE CONT WINCH TSTP TTIN TTOU URG; do
  trap "printf '%s\n' $signal >> \"\$1\"" $signal
done
printf 'ready\n' >> "$1"
while :; do
  read -r line
  [ "$?" -gt 128 ] || exit 0
done
"#;

struct Recorder {
    child: Child,
    input: Option<ChildStdin>,
    pinned: Option<Pinned>,
}

impl Recorder {
    fn started(program: &Path, log: &Path, own_group: bool) -> Self {
        let mut command = Command::new(program);
        command
            .arg(log)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if own_group {
            command.process_group(0);
        }
        let mut child = command.spawn().expect("the recorder starts");
        let input = child.stdin.take();
        let pinned = Some(Pinned::child(&child));
        Self {
            child,
            input,
            pinned,
        }
    }

    fn pinned(&self) -> &Pinned {
        self.pinned.as_ref().expect("the recorder is pinned")
    }

    /// `ended` closes the recorder's input and waits up to [`PATIENCE`] for its exit.
    fn ended(mut self) {
        drop(self.input.take());
        let begun = Instant::now();
        while begun.elapsed() < PATIENCE {
            if let Some(status) = self.child.try_wait().expect("the recorder is polled") {
                assert!(status.success(), "the recorder ends with {status}");
                if let Some(pinned) = self.pinned.take() {
                    pinned.released();
                }
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("the recorder ran past {PATIENCE:?}");
    }
}

/// `logged` waits up to [`PATIENCE`] for `log` to hold `lines` and returns what it holds.
fn logged(log: &Path, lines: &str) -> String {
    let begun = Instant::now();
    loop {
        let held = marker(log).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        let held = held.unwrap_or_default();
        if held == lines || begun.elapsed() > PATIENCE {
            return held;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_start_signals_no_process_outside_the_leader_s_group() {
    let scratch = Scratch::new();
    let recorder = scratch.stand_in("recorder", RECORDER);
    let logs = [
        scratch.path().join("apart.log"),
        scratch.path().join("beside.log"),
    ];
    let recorders = [
        Recorder::started(&recorder, &logs[0], true),
        Recorder::started(&recorder, &logs[1], false),
    ];
    for log in &logs {
        assert_eq!(logged(log, "ready\n"), "ready\n", "the recorder stands");
    }
    let clean = scratch.stand_in("clean", "printf out\nexit 0\n");
    let ended = started(&clean, &[], 30, 4096);
    let out = Ended::Clean {
        code: 0,
        stdout: b"out".to_vec(),
        stderr: Vec::new(),
    };
    assert_eq!(ended, out);
    let stalls = scratch.stand_in("stalls", "/bin/sleep 300 &\nexec /bin/sleep 300\n");
    let ended = started(&stalls, &[], 1, 4096);
    assert_eq!(
        ended,
        Ended::Stopped("the limit of 1 seconds passed".to_owned())
    );
    let (mut holders, fifo) = scratch.holders("holders");
    let body = "exec 3>\"$1\"\nprintf x >&3\nprintf out\nexec >/dev/null 2>&1\n/bin/sleep 300 &\n";
    let stays = scratch.stand_in("stays", body);
    let ended = started(&stays, &[fifo.to_str().expect("a UTF-8 path")], 30, 4096);
    assert_eq!(ended, out);
    assert!(
        holders.ended(),
        "the descendant in the leader's group is gone"
    );
    for (recorder, log) in recorders.iter().zip(&logs) {
        assert!(
            !recorder.pinned().ended(),
            "the recorder of {} runs",
            log.display()
        );
        assert_eq!(
            logged(log, "ready\n"),
            "ready\n",
            "no signal reached {}",
            log.display()
        );
    }
    for (recorder, log) in recorders.iter().zip(&logs) {
        assert!(
            recorder
                .pinned()
                .signal(libc::SIGUSR1)
                .expect("SIGUSR1 is sent")
        );
        assert_eq!(
            logged(log, "ready\nUSR1\n"),
            "ready\nUSR1\n",
            "the control's signal"
        );
    }
    for recorder in recorders {
        recorder.ended();
    }
    for log in &logs {
        let read = marker(log).expect("the log of a reaped recorder reads");
        let lines = String::from_utf8(read).expect("the log is UTF-8");
        assert_eq!(lines, "ready\nUSR1\n", "{} at its end", log.display());
    }
}
