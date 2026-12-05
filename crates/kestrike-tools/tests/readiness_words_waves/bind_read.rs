//! The read of RB-bind-volume's step 2, run over fixtures.
//!
//! No line of that read stands for no holder, so a holder's line the read fails to print is a miss, and
//! so is the error of a scan that could not read a process. Each case takes the read's commands from the
//! committed runbook and runs them with `/bin/sh` over files of its own under the scratch root, with a
//! bound on the wait for the shell.

use std::fs::{self, DirBuilder, File, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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

/// Runs `script` with `/bin/sh -c`, `arguments` behind it and `variables` added to the environment, and
/// returns what it wrote to standard output and to standard error. Both streams are files under
/// `scratch`, so the shell never waits for a reader. The shell leads a process group of its own; where
/// it has not ended in [`LIMIT`], the case kills the group, reaps the shell and fails.
fn shell(
    scratch: &Path,
    script: &str,
    arguments: &[&str],
    variables: &[(&str, &str)],
) -> (String, String) {
    let (out, err) = (scratch.join("out"), scratch.join("err"));
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .args(arguments)
        .envs(variables.iter().copied())
        .stdin(Stdio::null())
        .stdout(File::create(&out).expect("the output file is made"))
        .stderr(File::create(&err).expect("the error file is made"))
        .process_group(0)
        .spawn()
        .expect("the shell starts");
    let deadline = Instant::now() + LIMIT;
    loop {
        if child.try_wait().expect("the shell is waited on").is_some() {
            break;
        }
        if Instant::now() >= deadline {
            let group = libc::pid_t::try_from(child.id()).expect("a process id");
            // SAFETY: `kill` takes two integers. The shell is unreaped, so its id names it and the
            // group it leads.
            unsafe { libc::kill(-group, libc::SIGKILL) };
            child.wait().expect("the shell is reaped");
            panic!("the shell did not end in {LIMIT:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let text = |path: &Path| fs::read_to_string(path).expect("the stream's file is read");
    (text(&out), text(&err))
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
    let (out, err) = shell(&scratch.0, &script, &["sh", listing], &[("LC_ALL", "C")]);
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
        &scratch.0,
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
