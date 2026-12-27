use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::custody_tests::Scratch;
use crate::system::{available, end_group};

/// `gone` treats a read or parse failure for `/proc/{pid}/stat` and the states `Z` and `X` as
/// success. Any other state at or after the five-second deadline yields `false`.
pub(crate) fn gone(pid: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let state = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                let (_, rest) = stat.rsplit_once(')')?;
                rest.split_whitespace().next().map(str::to_owned)
            });
        match state.as_deref() {
            None | Some("Z" | "X") => return true,
            Some(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Some(_) => return false,
        }
    }
}

#[test]
fn a_live_group_ends_and_an_empty_group_reads_as_ended() {
    let mut child = Command::new("/bin/sh")
        .args(["-c", "sleep 60"])
        .process_group(0)
        .stdin(Stdio::null())
        .spawn()
        .expect("the group starts");
    let group = child.id();
    assert!(end_group(group).is_ok());
    let status = child.wait().expect("reaped");
    assert!(!status.success());
    assert!(gone(group));
    assert!(end_group(group).is_ok());
}

#[test]
fn the_ids_of_no_child_s_group_are_refused() {
    for group in [0, 1, u32::MAX] {
        assert!(end_group(group).is_err(), "{group}");
    }
}

#[test]
fn the_scratch_file_system_holds_free_bytes() {
    let scratch = Scratch::new("statvfs");
    assert!(available(&scratch.0).expect("read") > 0);
    assert!(available(Path::new("/no/such/place")).is_err());
}

fn stated(path: &Path) -> u64 {
    let output = Command::new("stat")
        .args(["-f", "-c", "%a %S"])
        .arg(path)
        .output()
        .expect("stat starts");
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).expect("UTF-8");
    let numbers: Vec<u64> = text
        .split_whitespace()
        .map(|number| number.parse().expect("a whole number"))
        .collect();
    let [blocks, size] = numbers.as_slice() else {
        panic!("stat prints {text:?}, not two numbers");
    };
    blocks * size
}

#[test]
fn the_free_bytes_are_the_blocks_an_unprivileged_writer_may_take() {
    let scratch = Scratch::new("bavail");
    let slack = 64 << 20;
    let before = stated(&scratch.0);
    let read = available(&scratch.0).expect("read");
    let after = stated(&scratch.0);
    let (low, high) = (before.min(after), before.max(after));
    assert!(
        low.saturating_sub(slack) <= read && read <= high.saturating_add(slack),
        "available reads {read} bytes where stat reads {before} before it and {after} behind it"
    );
}
