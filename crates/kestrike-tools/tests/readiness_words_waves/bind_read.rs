//! The read of RB-bind-volume's step 2, run over fixtures.
//!
//! No line of that read stands for no holder, so a holder's line the read fails to print is a miss, and
//! so is the error of a scan that could not read a process. Each case takes the read's commands from the
//! committed runbook and runs them with `/bin/sh` over files of its own under the scratch root, through
//! the crate's bounded start of a child.

use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use kestrike_tools::temp_dir::make_temp_dir;

use super::read;
use crate::scratch_support::scratch_root;

const RUNBOOK: &str = "docs/runbooks/failover/RB-bind-volume.md";

/// The longest wait for a shell that runs the read's commands. A run over a fixture takes well under a
/// second; the bound ends a shell that would not end, on a host however loaded.
const LIMIT: Duration = Duration::from_secs(120);

/// A case's directory under the scratch root. Dropping it opens each directory under it for its owner
/// and removes it, on a case's pass and on its failure alike.
struct Scratch(PathBuf);

impl Scratch {
    /// The path stands in a shell script and in a pattern of `grep -E` as text, so the case asks that
    /// it holds letters, digits, `/`, `.`, `_` and `-` alone.
    fn new() -> Self {
        let made = make_temp_dir("readiness-words-bind-", scratch_root())
            .expect("the case's directory is made");
        let plain = made.to_str().is_some_and(|path| {
            path.chars()
                .all(|each| each.is_ascii_alphanumeric() || "/._-".contains(each))
        });
        assert!(
            plain,
            "{}: the scratch path holds another character",
            made.display()
        );
        Self(made)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        opened(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Gives the owner every right on `directory` and on each directory under it, following no link.
fn opened(directory: &Path) {
    let _ = fs::set_permissions(directory, Permissions::from_mode(0o700));
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            opened(&entry.path());
        }
    }
}

/// The lines of the `sh` block of the runbook's step 2.
fn block() -> String {
    let text = read(RUNBOOK);
    let step = text
        .split_once("### Step 2:")
        .unwrap_or_else(|| panic!("{RUNBOOK}: no step 2"))
        .1;
    let fenced = step
        .split_once("```sh\n")
        .unwrap_or_else(|| panic!("{RUNBOOK}: step 2 holds no sh block"))
        .1;
    fenced
        .split_once("```")
        .unwrap_or_else(|| panic!("{RUNBOOK}: step 2's sh block does not end"))
        .0
        .to_owned()
}

/// Runs `script` with `/bin/sh -c` and `arguments` behind it, in an environment that holds the test
/// process's `PATH` and `variables` alone, and returns what it wrote to standard output and to standard
/// error. The shell starts through [`bounded`](crate::restart::bounded), which makes it the leader of a
/// process group of its own, reads both of its streams, and at [`LIMIT`] kills the group, reaps the shell
/// and fails the case. The calling thread is the shell's one waiter.
fn shell(script: &str, arguments: &[&str], variables: &[(&str, &str)]) -> (String, String) {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(script)
        .args(arguments)
        .env_clear()
        .envs(std::env::var_os("PATH").map(|path| ("PATH", path)))
        .envs(variables.iter().copied());
    let run = crate::restart::bounded(command, LIMIT);
    let text = |stream: Vec<u8>| String::from_utf8(stream).expect("the shell writes UTF-8");
    (text(run.stdout), text(run.stderr))
}

/// The ring scan prints each registered file whose name is one of the looked-for names, with or without
/// the kernel's escaped ` (deleted)` behind it, and no other slot: the kernel prints an unlinked file's
/// name with that suffix, and the bind tool strips the suffix before it compares the name. The case runs
/// the scan's own `grep` over a ring's listing of eight slots and expects the first four.
#[test]
fn a_committed_bind_runbook_s_ring_scan_prints_the_unlinked_file_a_ring_holds_registered() {
    let block = block();
    let scans: Vec<&str> = block
        .lines()
        .filter_map(|line| line.split_once("xargs -r ").map(|(_, command)| command))
        .filter(|command| {
            command.starts_with(r#"grep -H -E "^ *[0-9]+: "#) && command.ends_with('"')
        })
        .collect();
    let [scan] = scans[..] else {
        panic!("{RUNBOOK}: {} ring scans in step 2: {block}", scans.len());
    };
    let slots = [
        "/dev/nvme7n1",
        r"/dev/nvme7n1\040(deleted)",
        "ng7n1",
        r"/tmp/nvme7n1p2\040(deleted)",
        "/dev/nvme7n10",
        r"/dev/nvme7n1\040(deleted)x",
        "/dev/xnvme7",
        "<none>",
    ];
    let scratch = Scratch::new();
    let listing = scratch.0.join("fdinfo");
    let mut held = "UserFiles:\t8\n".to_owned();
    for (slot, name) in slots.iter().enumerate() {
        held.push_str(&format!("{slot:5}: {name}\n"));
    }
    held.push_str("UserBufs:\t0\n");
    fs::write(&listing, held).expect("the listing is written");
    let script = format!(r#"names="nvme7n1|nvme7n1p2|nvme7|ng7n1"; {scan} "$1""#);
    let listing = listing.to_str().expect("the scratch path is UTF-8");
    let (out, err) = shell(&script, &["sh", listing], &[("LC_ALL", "C")]);
    assert_eq!(err, "");
    let printed: Vec<&str> = out
        .lines()
        .map(|line| line.rsplit_once(": ").map_or(line, |(_, name)| name))
        .collect();
    assert_eq!(printed, slots[..4]);
}

/// A scan that could not read a process prints a line too. The case runs the read's scans over a tree
/// shaped as `/proc`. Task 100's `maps` cannot be read. Task 200 holds the wanted file by descriptor
/// and maps a wanted name, and its descriptor 5 is on a file that is gone, as an ended process leaves
/// it. Task 300 holds a ring with an unlinked file registered. Each `net` directory refuses its listing,
/// as the kernel does for a process that ended and is not reaped, and no scan may open one. The read
/// prints the three holders and then the error of task 100, and nothing for the descriptor that is gone.
/// The mode of a `net` directory refuses a user that directory modes bind: under root, which passes
/// them, a scan that opened a `net` directory would list it without an error, so there the case passes
/// with the block's prune of `net` taken out.
#[test]
fn a_committed_bind_runbook_s_read_prints_the_error_of_a_scan_that_could_not_read() {
    let block = block();
    let scans = block
        .split_once("paste -s -d ';'\n")
        .unwrap_or_else(|| panic!("{RUNBOOK}: step 2's block prints no looked-for numbers"))
        .1;
    assert!(scans.contains("find /proc "), "{scans}");
    let scratch = Scratch::new();
    let root = scratch.0.to_str().expect("the scratch path is UTF-8");
    let proc = format!("{root}/proc");
    let held = format!("{root}/held");
    fs::write(&held, "held\n").expect("the held file is written");
    let task = |pid: &str| format!("{proc}/{pid}/task/{pid}");
    for pid in ["100", "200", "300"] {
        fs::create_dir_all(format!("{}/fd", task(pid))).expect("the task's directory is made");
        for net in [format!("{proc}/{pid}/net"), format!("{}/net", task(pid))] {
            DirBuilder::new()
                .mode(0o000)
                .create(net)
                .expect("the net directory is made");
        }
    }
    fs::create_dir(format!("{}/maps", task("100"))).expect("the unreadable maps is made");
    symlink(&held, format!("{}/fd/4", task("200"))).expect("the descriptor is linked");
    symlink(format!("{root}/gone"), format!("{}/fd/5", task("200")))
        .expect("the descriptor is linked");
    let mapping = "ffff8000-ffff9000 rw-s 00000000 103:00 12                    /dev/nvme7n1";
    let other = "ffff9000-ffffa000 r--p 00000000 103:02 7 /usr/lib/libc.so.6";
    fs::write(
        format!("{}/maps", task("200")),
        format!("{mapping}\n{other}\n"),
    )
    .expect("the maps is written");
    fs::write(format!("{}/maps", task("300")), "").expect("the maps is written");
    symlink("anon_inode:[io_uring]", format!("{}/fd/3", task("300")))
        .expect("the ring's descriptor is linked");
    fs::create_dir(format!("{}/fdinfo", task("300"))).expect("the listing's directory is made");
    let slot = r"    0: /dev/nvme7n1\040(deleted)";
    fs::write(
        format!("{}/fdinfo/3", task("300")),
        format!("UserFiles:\t1\n{slot}\nUserBufs:\t0\n"),
    )
    .expect("the ring's listing is written");
    let want = format!("regular file 0:0 {proc}");
    let (out, err) = shell(
        &scans.replace("/proc", &proc),
        &[],
        &[("want", &want), ("names", "nvme7n1|nvme7")],
    );
    assert_eq!(err, "");
    let printed: Vec<&str> = out.lines().collect();
    assert_eq!(
        printed,
        [
            format!("regular file 0:0 {}/fd/4", task("200")),
            format!("{}/maps:{mapping}", task("200")),
            format!("{}/fdinfo/3:{slot}", task("300")),
            format!("grep: {}/maps: Is a directory", task("100")),
        ]
    );
}
