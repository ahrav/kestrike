//! The read of RB-bind-volume's step 2, `scripts/bind-holders.sh`, run over fixtures and over the host.
//!
//! No line of that read stands for no holder, so a holder's line the read fails to print is a miss, and
//! so is the error of a scan that could not read a process. A caller refuses a bind on the read's exit
//! status, so the status follows the lines. A holder's line starts with the mark of the scan that printed
//! it, [`CONFIRMED`] or [`NAME_ONLY`], and an error's line carries none: a line of the first mark names
//! the holder that a device number confirmed at the scan, and a caller stops what such a line names
//! only behind step 2's read at the stop. The cases that run the read take its commands
//! from the committed script and run them with `/bin/sh`, through the crate's bounded start of a child:
//! a case over fixtures runs a shell for each tree it reads, the locale's case one more for each locale
//! it asks the host for, the two live cases share one read of the
//! host, the case of the runbook's routes compares text and runs no shell, and the case of the read at
//! the stop runs, for each of its two trees, one shell for the scan and then, for each comparison, one
//! for each read it takes from the runbook, in the step's order: the re-read of the entry, the read of
//! the process's unit and the read of its start. The script
//! takes no root as an input, so that no option or variable turns a read for a bind away from the host; a
//! case that reads a tree of its own rewrites `/proc` and `/sys` in the text it runs.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::ops::Range;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::host_stop::posix_seconds;
use kestrike_tools::readiness::spans;
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::tools::activation_records::step_span;

use super::read;
use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const SCRIPT: &str = "scripts/bind-holders.sh";

const RUNBOOK: &str = "docs/runbooks/failover/RB-bind-volume.md";

/// The mark that starts a holder's line of the scan by device number: a descriptor or a mapping that is
/// open on one of the device numbers the read looks for.
const CONFIRMED: &str = "device confirmed: ";

/// The mark that starts a holder's line of the two scans by name, of a task's `maps` and of a ring's
/// registered files: a line of `maps` ends in a looked-for name behind a `/` or a blank, a ring's slot
/// holds that name alone or behind a `/`, and neither scan compared a device number.
const NAME_ONLY: &str = "name match only: ";

/// The longest wait for a shell that runs the read's commands over a fixture. Such a run takes well
/// under a second; the bound ends a shell that would not end, on a host however loaded.
const LIMIT: Duration = Duration::from_secs(120);

/// The longest wait for a shell that runs the read over the host's `/proc`. The read's time follows the
/// host's tasks and their descriptors: it took 75 seconds on a host of 4,184 processes under a load
/// average of 100.
const HOST_LIMIT: Duration = Duration::from_secs(900);

/// A case's directory under the scratch root. Dropping it opens each directory under it for its
/// owner, and the helper it holds then tries to remove it by the path it was made at, ignoring a
/// failed removal, on a case's pass and on its failure alike.
struct Tree(Scratch);

impl Tree {
    /// The path stands in a shell script and in a pattern of `grep -E` as text, so the case asks that
    /// it holds letters, digits, `/`, `.`, `_` and `-` alone. The path is the one the checked
    /// helper made, below the scratch root's resolved path: where the root is reached through a
    /// link, the assertion reads the path the link leads to and not the link's own spelling.
    fn new() -> Self {
        let made = Scratch::within(scratch_root(), "readiness-words-bind");
        let plain = made.0.to_str().is_some_and(|path| {
            path.chars()
                .all(|each| each.is_ascii_alphanumeric() || "/._-".contains(each))
        });
        assert!(
            plain,
            "{}: the scratch path holds another character",
            made.0.display()
        );
        Self(made)
    }

    fn path(&self) -> &Path {
        &self.0.0
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        opened(self.path());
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

/// What a shell's run left: the code it exited with, and what it wrote to standard output and to
/// standard error.
struct Ran {
    code: Option<i32>,
    out: String,
    err: String,
}

impl Ran {
    fn lines(&self) -> Vec<&str> {
        self.out.lines().collect()
    }
}

/// Runs `script` with `/bin/sh -c` and `arguments` behind it, in an environment that holds the test
/// process's `PATH` and `variables` alone, and returns its code and what it wrote to standard output
/// and to standard error. The shell starts through [`bounded`](crate::restart::bounded), which makes it
/// the leader of a process group of its own, reads both of its streams, and at `limit` kills the group,
/// reaps the shell and fails the case. The calling thread is the shell's one waiter.
fn shell_within(
    limit: Duration,
    script: &str,
    arguments: &[&str],
    variables: &[(&str, &str)],
) -> Ran {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(script)
        .args(arguments)
        .env_clear()
        .envs(std::env::var_os("PATH").map(|path| ("PATH", path)))
        .envs(variables.iter().copied());
    let run = crate::restart::bounded(command, limit);
    let text = |stream: Vec<u8>| String::from_utf8(stream).expect("the shell writes UTF-8");
    Ran {
        code: run.status.code(),
        out: text(run.stdout),
        err: text(run.stderr),
    }
}

/// [`shell_within`] at [`LIMIT`], for a run over a fixture.
fn shell(script: &str, arguments: &[&str], variables: &[(&str, &str)]) -> Ran {
    shell_within(LIMIT, script, arguments, variables)
}

/// The ring scan prints each registered file whose name is one of the looked-for names, with or without
/// the kernel's escaped ` (deleted)` behind it, and no other slot: the kernel prints an unlinked file's
/// name with that suffix, and the bind tool strips the suffix before it compares the name. The case runs
/// the scan's own `grep` over a ring's listing of eight slots and expects the first four.
#[test]
fn a_committed_bind_runbook_s_ring_scan_prints_the_unlinked_file_a_ring_holds_registered() {
    let block = read(SCRIPT);
    let scans: Vec<&str> = block
        .lines()
        .filter_map(|line| line.split_once("xargs -r ").map(|(_, command)| command))
        .filter(|command| {
            command.starts_with(r#"grep -H -E "^ *[0-9]+: "#) && command.ends_with('"')
        })
        .collect();
    let [scan] = scans[..] else {
        panic!("{SCRIPT}: {} ring scans: {block}", scans.len());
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
    let scratch = Tree::new();
    let listing = scratch.path().join("fdinfo");
    let mut held = "UserFiles:\t8\n".to_owned();
    for (slot, name) in slots.iter().enumerate() {
        held.push_str(&format!("{slot:5}: {name}\n"));
    }
    held.push_str("UserBufs:\t0\n");
    fs::write(&listing, held).expect("the listing is written");
    let script = format!(r#"names="nvme7n1|nvme7n1p2|nvme7|ng7n1"; {scan} "$1""#);
    let listing = listing.to_str().expect("the scratch path is UTF-8");
    let ran = shell(&script, &["sh", listing], &[("LC_ALL", "C")]);
    assert_eq!(ran.err, "");
    let printed: Vec<&str> = ran
        .lines()
        .into_iter()
        .map(|line| line.rsplit_once(": ").map_or(line, |(_, name)| name))
        .collect();
    assert_eq!(printed, slots[..4]);
}

/// A scan that could not read a process prints a line too. The case runs the read's scans over a tree
/// shaped as `/proc`. Task 100's `maps` cannot be read. Task 200 holds the wanted file by descriptor
/// and maps a wanted name, and its descriptor 5 is on a file that is gone, as an ended process leaves
/// it. Task 300 holds a ring with an unlinked file registered. Each `net` directory refuses its listing,
/// as the kernel does for a process that ended and is not reaped, and no scan may open one. The read
/// prints the three holders, each behind the mark of its scan and each line of a scan by name with one
/// blank for a run of blanks, and then the error of task 100 with no
/// mark, nothing for the descriptor that is gone, and exits 1.
/// The mode of a `net` directory refuses a user that directory modes bind: under root, which passes
/// them, a scan that opened a `net` directory would list it without an error, so there the case passes
/// with the script's prune of `net` taken out.
#[test]
fn a_committed_bind_runbook_s_read_prints_the_error_of_a_scan_that_could_not_read() {
    let block = read(SCRIPT);
    let scans = block
        .split_once("paste -s -d ';'\n")
        .unwrap_or_else(|| panic!("{SCRIPT}: the script prints no looked-for numbers"))
        .1;
    assert!(scans.contains("find /proc "), "{scans}");
    let scratch = Tree::new();
    let root = scratch.path().to_str().expect("the scratch path is UTF-8");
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
    let ran = shell(
        &scans.replace("/proc", &proc),
        &[],
        &[("want", &want), ("names", "nvme7n1|nvme7")],
    );
    assert_eq!(ran.err, "");
    assert_eq!(ran.code, Some(1));
    assert_eq!(
        ran.lines(),
        [
            format!("{CONFIRMED}regular file 0:0 {}/fd/4", task("200")),
            format!(
                "{NAME_ONLY}{}/maps:ffff8000-ffff9000 rw-s 00000000 103:00 12 /dev/nvme7n1",
                task("200")
            ),
            format!(
                r"{NAME_ONLY}{}/fdinfo/3: 0: /dev/nvme7n1\040(deleted)",
                task("300")
            ),
            format!("grep: {}/maps: Is a directory", task("100")),
        ]
    );
}

/// The two headings of a read for controller `nvme7` over [`sys`]'s tree, with `{zero}` and `{full}` in
/// the place of the two character devices' numbers.
const HEADINGS: [&str; 2] = [
    "looks for: nvme7n1|nvme7n1p1|nvme7|ng7n1",
    "block special file 103:7;block special file 103:8;character special file {zero};\
     character special file {full}",
];

/// The names the kernel gives the initial PID namespace and the initial user namespace, and a `CapEff`
/// that holds every capability of Linux 6.12.
const PID_NAMESPACE: &str = "pid:[4026531836]";
const USER_NAMESPACE: &str = "user:[4026531837]";
const CAPABILITIES: &str = "000001ffffffffff";

/// The device number of the node at `path`, as `stat -c %t:%T` prints it and as sysfs prints it.
fn device(path: &str) -> (String, String) {
    let number = fs::metadata(path)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
        .rdev();
    let (major, minor) = (libc::major(number), libc::minor(number));
    (format!("{major:x}:{minor:x}"), format!("{major}:{minor}\n"))
}

/// Makes under `root` a tree shaped as the sysfs of controller `nvme7` with `namespaces` and the
/// partition `nvme7n1p1` of the block device `nvme7n1`, and returns the read's two headings for it. The
/// controller's character device carries the device number of `/dev/zero` and the namespace's character
/// device that of `/dev/full`, so a descriptor on one of those two nodes is a descriptor on a device the
/// read looks for. The block devices carry numbers that no node of a case has.
fn sys(root: &Path, namespaces: &[&str]) -> Vec<String> {
    let (controller, disk) = (root.join("class/nvme/nvme7"), root.join("block/nvme7n1"));
    for name in namespaces.iter().chain(&["ng7n1"]) {
        fs::create_dir_all(controller.join(name)).expect("the controller's entry is made");
    }
    fs::create_dir_all(disk.join("nvme7n1p1")).expect("the partition is made");
    let (zero, full) = (device("/dev/zero"), device("/dev/full"));
    for (path, number) in [
        (disk.join("dev"), "259:7\n"),
        (disk.join("nvme7n1p1/dev"), "259:8\n"),
        (controller.join("dev"), zero.1.as_str()),
        (controller.join("ng7n1/dev"), full.1.as_str()),
    ] {
        fs::write(path, number).expect("the device number is written");
    }
    HEADINGS
        .iter()
        .map(|line| line.replace("{zero}", &zero.0).replace("{full}", &full.0))
        .collect()
}

/// The mount table a case answers the script's read of `/proc/self/mounts` with, over the trees the case
/// has the script read as `/proc` and `/sys`.
#[derive(Clone, Copy, Debug)]
enum Table {
    /// Each tree once and under its own file system, beside a mount elsewhere.
    Plain,
    /// The plain table with a mount below `/proc` that is no process's directory and one at a name that
    /// only starts as a process number.
    Beside,
    /// `/proc` mounted with `hidepid` as its one option.
    Hidden,
    /// `/proc` mounted with `hidepid` behind other options.
    HiddenLast,
    /// A mount at process 200's directory.
    AtProcess,
    /// A mount inside process 200's directory.
    InsideProcess,
    /// Another file system at `/proc` and no procfs.
    OtherAtProc,
    /// A second mount over the procfs at `/proc`.
    SecondOverProc,
    /// A mount at the class tree of `/sys`.
    AtClass,
    /// A mount inside the block tree of `/sys`.
    InsideBlock,
    /// Two rows of sysfs at `/sys`.
    DoubledSys,
    /// No table to read.
    Absent,
}

impl Table {
    /// The table's text over the trees `proc` and `sys`, or nothing for a table that cannot be read.
    fn text(self, proc: &str, sys: &str) -> Option<String> {
        let options = "rw,nosuid,nodev,noexec,relatime";
        let procfs = format!("proc {proc} proc {options} 0 0");
        let sysfs = format!("sysfs {sys} sysfs {options} 0 0");
        let elsewhere = "tmpfs /run tmpfs rw,nosuid,nodev 0 0".to_owned();
        let over = |path: String| format!("tmpfs {path} tmpfs rw 0 0");
        let rows = match self {
            Self::Plain => vec![procfs, sysfs, elsewhere],
            Self::Beside => vec![
                procfs,
                sysfs,
                format!("systemd-1 {proc}/sys/fs/binfmt_misc autofs rw 0 0"),
                over(format!("{proc}/200x")),
            ],
            Self::Hidden => vec![format!("proc {proc} proc hidepid=2 0 0"), sysfs, elsewhere],
            Self::HiddenLast => vec![
                format!("proc {proc} proc {options},hidepid=invisible 0 0"),
                sysfs,
                elsewhere,
            ],
            Self::AtProcess => vec![procfs, sysfs, over(format!("{proc}/200"))],
            Self::InsideProcess => vec![procfs, sysfs, over(format!("{proc}/200/fd"))],
            Self::OtherAtProc => vec![over(proc.to_owned()), sysfs, elsewhere],
            Self::SecondOverProc => vec![procfs, over(proc.to_owned()), sysfs],
            Self::AtClass => vec![procfs, sysfs, over(format!("{sys}/class"))],
            Self::InsideBlock => vec![procfs, sysfs, over(format!("{sys}/block/nvme7n1"))],
            Self::DoubledSys => vec![procfs, sysfs.clone(), sysfs],
            Self::Absent => return None,
        };
        Some(rows.iter().map(|row| format!("{row}\n")).collect())
    }
}

/// What a case answers the script's reads of its access with. `user` is what `id -u` prints.
/// `namespace` and `user_namespace` are the targets of the links `ns/pid` and `ns/user`,
/// `capabilities` the `CapEff` of `status` and `table` the text of `mounts`, in the directory the script
/// reads in the place of `/proc/self`; each of the first three is left out for `None`, and the table for
/// [`Table::Absent`]. With `own` the case answers nothing: the script reads its access as it stands, `id`
/// and the `self` of the tree it reads as `/proc`.
#[derive(Clone, Copy)]
struct Access<'a> {
    user: &'a str,
    namespace: Option<&'a str>,
    user_namespace: Option<&'a str>,
    capabilities: Option<&'a str>,
    table: Table,
    own: bool,
}

/// Root in the initial PID and user namespaces with every capability, over a plain mount table.
const HOST: Access<'static> = Access {
    user: "0",
    namespace: Some(PID_NAMESPACE),
    user_namespace: Some(USER_NAMESPACE),
    capabilities: Some(CAPABILITIES),
    table: Table::Plain,
    own: false,
};

/// Runs the read's script with every `/sys` of its text read as `sys_root` and every `/proc` as
/// `proc_root`, and `arguments` behind it, at [`LIMIT`] over a tree of the case's and at [`HOST_LIMIT`]
/// over the host's `/proc`. The script refuses a caller that the host's `/proc` may not
/// show every process, and takes no input for that either: the case answers `id -u` by a shell function
/// ahead of the text, and has the script read a directory under `scratch` in the place of `/proc/self`,
/// which the script's own `readlink`, `sed` and `cat` read.
fn bind_read(
    scratch: &Path,
    sys_root: &str,
    proc_root: &str,
    arguments: &[&str],
    access: Access<'_>,
) -> Ran {
    bind_read_under(scratch, sys_root, proc_root, arguments, access, &[])
}

/// [`bind_read`] with `variables` in the shell's environment beside the test process's `PATH`, as a
/// caller's locale.
fn bind_read_under(
    scratch: &Path,
    sys_root: &str,
    proc_root: &str,
    arguments: &[&str],
    access: Access<'_>,
    variables: &[(&str, &str)],
) -> Ran {
    bind_read_behind(
        "", scratch, sys_root, proc_root, arguments, access, variables,
    )
}

/// [`bind_read_under`] with the shell text `ahead` in front of the script's own, as it is written: no
/// root of it is rewritten. A function of `ahead` that carries a program's name stands in for that
/// program wherever the script calls it, so a case can change its tree at one of the script's reads.
fn bind_read_behind(
    ahead: &str,
    scratch: &Path,
    sys_root: &str,
    proc_root: &str,
    arguments: &[&str],
    access: Access<'_>,
    variables: &[(&str, &str)],
) -> Ran {
    let mut text = read(SCRIPT);
    let answers = make_temp_dir("access-", scratch).expect("the access directory is made");
    if !access.own {
        fs::create_dir(answers.join("ns")).expect("the links' directory is made");
        for (name, link) in [("pid", access.namespace), ("user", access.user_namespace)] {
            if let Some(link) = link {
                symlink(link, answers.join("ns").join(name)).expect("the namespace is linked");
            }
        }
        let effective =
            (access.capabilities).map_or(String::new(), |set| format!("CapEff:\t{set}\n"));
        fs::write(
            answers.join("status"),
            format!("Name:\tsh\nCapPrm:\t{CAPABILITIES}\n{effective}CapBnd:\t{CAPABILITIES}\n"),
        )
        .expect("the status is written");
        if let Some(table) = access.table.text(proc_root, sys_root) {
            fs::write(answers.join("mounts"), table).expect("the mount table is written");
        }
        text = format!(
            "id() {{ echo '{}'; }}\n{}",
            access.user,
            text.replace("/proc/self/", "\0/")
        );
    }
    let roots = regex::Regex::new(r"/(proc|sys)\b").expect("the pattern compiles");
    let text = roots.replace_all(&text, |found: &regex::Captures<'_>| match &found[1] {
        "proc" => proc_root.to_owned(),
        _ => sys_root.to_owned(),
    });
    let text = text.replace('\0', answers.to_str().expect("the scratch path is UTF-8"));
    let text = format!("{ahead}{text}");
    let mut words = vec!["bind-holders.sh"];
    words.extend(arguments);
    let limit = if proc_root == "/proc" {
        HOST_LIMIT
    } else {
        LIMIT
    };
    shell_within(limit, &text, &words, variables)
}

/// A case's tree: `sys` and `proc` under the scratch directory, as text.
fn roots(scratch: &Tree) -> (String, String) {
    let root = scratch.path().to_str().expect("the scratch path is UTF-8");
    (format!("{root}/sys"), format!("{root}/proc"))
}

/// Makes task `pid` of the tree `proc`, with an empty descriptor table and an empty `maps`, and returns
/// its directory.
fn task(proc: &str, pid: &str) -> PathBuf {
    let task = PathBuf::from(format!("{proc}/{pid}/task/{pid}"));
    fs::create_dir_all(task.join("fd")).expect("the task's directory is made");
    fs::write(task.join("maps"), "").expect("the maps is written");
    task
}

/// What process 200 of a tree holds.
#[derive(Clone, Copy, Debug)]
enum Holder {
    Nothing,
    Descriptor,
    MappedDevice,
    MappedName,
    MappedUnlinked,
    MappedBare,
    MappedBlank,
    MappedLinked,
    MappedVeiled,
    MappedEdges,
    MappedPadded,
    MappedSpread,
    Ring,
    RingVeiled,
    RingPadded,
    Unreadable,
    Ended,
}

const NEAR: &str = "ffff6000-ffff7000 rw-s 00000000 103:09 12                    /dev/nvme7n10\n\
                    ffff7000-ffff8000 rw-s 00000000 103:0a 13                    /dev/xnvme7n1";

/// `line`, the text of a scan by name behind its mark, as that scan prints it: `?` stands for each byte
/// outside printable ASCII, one blank for each run of blanks, and `?` for each blank between the words
/// of a mark.
fn printable(line: &str) -> String {
    let mut shown = String::new();
    for byte in line.bytes() {
        let each = match byte {
            b' '..=b'~' => char::from(byte),
            _ => '?',
        };
        if each != ' ' || !shown.ends_with(' ') {
            shown.push(each);
        }
    }
    shown
        .replace("device confirmed:", "device?confirmed:")
        .replace("name match only:", "name?match?only:")
}

impl Holder {
    /// Gives `task`, process 200's, what the holder holds, and returns the lines the read prints for it.
    fn place(self, task: &Path, scratch: &Path) -> Vec<String> {
        let zero = device("/dev/zero").0;
        let shown = task.display();
        let mapped = |line: &str| {
            fs::write(task.join("maps"), format!("{NEAR}\n{line}\n")).expect("the maps is written");
        };
        let maps = |line: &str| {
            mapped(line);
            let printed = printable(&format!("{shown}/maps:{line}"));
            vec![format!("{NAME_ONLY}{printed}")]
        };
        let registered = |slot: &str| {
            symlink("anon_inode:[io_uring]", task.join("fd/3")).expect("the ring is linked");
            fs::create_dir(task.join("fdinfo")).expect("the listing's directory is made");
            fs::write(
                task.join("fdinfo/3"),
                format!("UserFiles:\t1\n{slot}\nUserBufs:\t0\n"),
            )
            .expect("the ring's listing is written");
        };
        let ring = |slot: &str| {
            registered(slot);
            let printed = printable(&format!("{shown}/fdinfo/3:{slot}"));
            vec![format!("{NAME_ONLY}{printed}")]
        };
        // A name with a carriage return, an escape sequence, a delete character and a character outside
        // ASCII, which would redraw the line's start on a terminal: a scan by name prints `?` for each
        // such byte.
        let veiled = format!("/srv/\r{CONFIRMED}\x1b[K\x7f\u{9b}/nvme7n1");
        // A name that pads itself with blanks to the width of a terminal's row, so that the words of
        // each mark and a line as the scan by device number prints it would start the rows behind it:
        // a scan by name prints one blank for each run and breaks the words of each mark.
        let pad = " ".repeat(200);
        let padded = format!(
            "/srv/x{pad}{NAME_ONLY}{pad}{CONFIRMED}block special file 103:7 /proc/1/task/1/fd/nvme7n1"
        );
        let unpadded = "/srv/x name?match?only: device?confirmed: block special file 103:7 \
                        /proc/1/task/1/fd/nvme7n1";
        match self {
            Self::Nothing => Vec::new(),
            Self::Descriptor => {
                symlink("/dev/zero", task.join("fd/4")).expect("the descriptor is linked");
                vec![format!(
                    "{CONFIRMED}character special file {zero} {shown}/fd/4"
                )]
            }
            Self::MappedDevice => {
                let process = task.parent().and_then(Path::parent).expect("the process");
                fs::create_dir(process.join("map_files")).expect("the mappings are made");
                symlink("/dev/zero", process.join("map_files/ffff8000-ffff9000"))
                    .expect("the mapping is linked");
                vec![format!(
                    "{CONFIRMED}character special file {zero} {}/map_files/ffff8000-ffff9000",
                    process.display()
                )]
            }
            Self::MappedName => {
                maps("ffff8000-ffff9000 rw-s 00000000 103:08 12                    /dev/nvme7n1p1")
            }
            Self::MappedUnlinked => maps(
                "ffff8000-ffff9000 rw-s 00000000 103:07 12                    /dev/nvme7n1 (deleted)",
            ),
            Self::MappedBare => {
                maps("ffff8000-ffff9000 rw-s 00000000 00:05 12                     nvme7n1")
            }
            // The file's own name is `my nvme7n1`: the scan of `maps` takes a looked-for name behind a
            // blank as it takes one behind a `/`.
            Self::MappedBlank => {
                maps("ffff8000-ffff9000 rw-s 00000000 fd:01 12                    /srv/my nvme7n1")
            }
            // The file of this name carries a device number the read looks for, and the scan of `maps`
            // still prints it as a name match: the mark follows the scan, and no second look at the file.
            Self::MappedLinked => {
                let named = scratch.join("nvme7n1");
                symlink("/dev/zero", &named).expect("the name is linked");
                maps(&format!(
                    "ffff8000-ffff9000 rw-s 00000000 00:05 12                    {}",
                    named.display()
                ))
            }
            Self::MappedVeiled => maps(&format!(
                "ffff8000-ffff9000 rw-s 00000000 fd:01 12                    {veiled}"
            )),
            // The name holds the two bytes at each end of printable ASCII: the unit separator and the
            // blank, the tilde and the delete character. The scan prints the blank and the tilde as
            // they are and `?` for the two bytes outside them. The expected line is written out.
            Self::MappedEdges => {
                mapped(
                    "ffff8000-ffff9000 rw-s 00000000 fd:01 12                    /srv/a\x1f !~\x7fz/nvme7n1",
                );
                vec![format!(
                    "{NAME_ONLY}{shown}/maps:ffff8000-ffff9000 rw-s 00000000 fd:01 12 /srv/a? !~?z/nvme7n1"
                )]
            }
            // The expected line is written out, and not taken from `printable`.
            Self::MappedPadded => {
                mapped(&format!(
                    "ffff8000-ffff9000 rw-s 00000000 fd:01 12                    {padded}"
                ));
                vec![format!(
                    "{NAME_ONLY}{shown}/maps:ffff8000-ffff9000 rw-s 00000000 fd:01 12 {unpadded}"
                )]
            }
            // The name holds the words of each mark with two blanks between them, and each mark once
            // more as it is written: the scan prints one blank for the run ahead of its break of a
            // mark's words, and breaks each place of a mark. The expected line is written out.
            Self::MappedSpread => {
                mapped(
                    "ffff8000-ffff9000 rw-s 00000000 fd:01 12                    /srv/x device  confirmed: \
                     name  match only: device confirmed: name match only: /nvme7n1",
                );
                vec![format!(
                    "{NAME_ONLY}{shown}/maps:ffff8000-ffff9000 rw-s 00000000 fd:01 12 /srv/x device?confirmed: \
                     name?match?only: device?confirmed: name?match?only: /nvme7n1"
                )]
            }
            Self::Ring => ring("    0: /dev/nvme7n1"),
            Self::RingVeiled => ring(&format!("    0: {veiled}")),
            Self::RingPadded => {
                registered(&format!("    0: {padded}"));
                vec![format!("{NAME_ONLY}{shown}/fdinfo/3: 0: {unpadded}")]
            }
            Self::Unreadable => {
                fs::remove_file(task.join("maps")).expect("the maps is removed");
                fs::create_dir(task.join("maps")).expect("the unreadable maps is made");
                vec![format!("grep: {shown}/maps: Is a directory")]
            }
            Self::Ended => {
                symlink(scratch.join("gone"), task.join("fd/5")).expect("the descriptor is linked");
                Vec::new()
            }
        }
    }
}

/// The holders of the table's rows, in the order the cases read them.
const HOLDERS: [Holder; 17] = [
    Holder::Nothing,
    Holder::Descriptor,
    Holder::MappedDevice,
    Holder::MappedName,
    Holder::MappedUnlinked,
    Holder::MappedBare,
    Holder::MappedBlank,
    Holder::MappedLinked,
    Holder::MappedVeiled,
    Holder::MappedEdges,
    Holder::MappedPadded,
    Holder::MappedSpread,
    Holder::Ring,
    Holder::RingVeiled,
    Holder::RingPadded,
    Holder::Unreadable,
    Holder::Ended,
];

/// One row of the table of holders: a tree shaped as `/proc`, read in the place of the host's with
/// `variables` in the shell's environment. Process 100 holds near misses only: a node of another
/// number, files whose names start or end with a wanted name, and a ring whose registered files are
/// such files. Process 200 holds `holder`. The read prints its two headings and the holder's lines, and
/// exits 0 with no line behind the headings and 1 with one.
fn reads_the_holder(holder: Holder, variables: &[(&str, &str)]) {
    let row = format!("{holder:?} under {variables:?}");
    let scratch = Tree::new();
    let (sys_root, proc) = roots(&scratch);
    let headings = sys(Path::new(&sys_root), &["nvme7n1"]);
    let other = scratch.path().join("other");
    fs::write(&other, "other\n").expect("the other file is written");
    let idle = task(&proc, "100");
    let held = task(&proc, "200");
    symlink(&other, idle.join("fd/3")).expect("the descriptor is linked");
    symlink("/dev/null", idle.join("fd/4")).expect("the descriptor is linked");
    symlink("anon_inode:[io_uring]", idle.join("fd/6")).expect("the ring is linked");
    fs::write(idle.join("maps"), format!("{NEAR}\n")).expect("the maps is written");
    fs::create_dir(idle.join("fdinfo")).expect("the listing's directory is made");
    fs::write(
        idle.join("fdinfo/6"),
        "UserFiles:\t2\n    0: /dev/xnvme7n1\n    1: /dev/nvme7n10\n",
    )
    .expect("the ring's listing is written");
    let expected = holder.place(&held, scratch.path());
    let ran = bind_read_under(
        scratch.path(),
        &sys_root,
        &proc,
        &["nvme7"],
        HOST,
        variables,
    );
    assert_eq!(ran.err, "", "{row}");
    let printed: Vec<String> = headings.iter().chain(&expected).cloned().collect();
    assert_eq!(ran.lines(), printed, "{row}");
    let code = if expected.is_empty() { 0 } else { 1 };
    assert_eq!(ran.code, Some(code), "{row}");
}

/// A caller refuses a bind on the read's exit status, so the status follows the lines: 0 with none
/// behind the two headings, 1 with a holder's line or an error's. Each row of [`HOLDERS`] is a tree of
/// [`reads_the_holder`], read with no variable but `PATH`. A tree shows the script's comparisons and its
/// status; it does not show what a kernel lists for the holder of a block device.
#[test]
fn the_bind_read_exits_0_only_where_it_prints_no_line_behind_its_two_headings() {
    for holder in HOLDERS {
        reads_the_holder(holder, &[]);
    }
}

/// The locales the locale's case names for the caller, where the host has them.
const UTF_8_LOCALES: [&str; 3] = ["C.UTF-8", "en_US.UTF-8", "de_DE.UTF-8"];

/// What the locale's case prints where the host has none of [`UTF_8_LOCALES`].
const SKIPPED_WITHOUT_A_UTF_8_LOCALE: &str = "skipped: the read under a caller's UTF-8 locale needs a host that has one of the case's \
     locales, and this host has none";

/// The script sets the C locale for its scans and for the stages behind them, so a scan's lines and the
/// errors its filter drops do not follow the locale of the script's caller. Without that setting, under
/// a UTF-8 locale, `sed` takes the two bytes of a character outside ASCII as one character and prints
/// one `?` for them, `stat` can name a device's type in that locale's language, which the scan by
/// device number does not look for, and a program's error for a file that is gone can read otherwise
/// than the filter's two texts. The case reads each row of [`HOLDERS`] with `LC_ALL` set to each of
/// [`UTF_8_LOCALES`] that the host has, and expects of each row what the table's case expects with no
/// locale set. A locale counts where `sed` under it prints one `?` for a character of two bytes. Where
/// the host has none, the case prints [`SKIPPED_WITHOUT_A_UTF_8_LOCALE`] and reads no tree. A locale's
/// row shows `stat`'s words only on a host whose `stat` is translated for it.
#[test]
fn the_bind_read_prints_the_same_lines_under_a_caller_s_utf_8_locale() {
    let one_character = r"printf '\302\233\n' | sed 's/[^ -~]/?/g'";
    let locales: Vec<&str> = UTF_8_LOCALES
        .into_iter()
        .filter(|locale| shell(one_character, &[], &[("LC_ALL", locale)]).out == "?\n")
        .collect();
    if locales.is_empty() {
        println!("{SKIPPED_WITHOUT_A_UTF_8_LOCALE}");
        return;
    }
    for locale in locales {
        for holder in HOLDERS {
            reads_the_holder(holder, &[("LC_ALL", locale)]);
        }
    }
}

/// A holder's line carries the mark of the scan that printed it, and a line of either mark ends the read
/// with exit 1. Process 200 holds the namespace's character device by a descriptor, which the scan by
/// device number prints behind [`CONFIRMED`]. Process 300 maps a file whose last name is the namespace's
/// and whose device is another, which the scan of `maps` prints behind [`NAME_ONLY`]: that scan compared
/// the name alone. The rows are both processes, the first alone and the second alone. A caller that
/// stopped what every line names would stop process 300, which holds no device of the namespace; the mark
/// tells the two apart, and the status refuses a bind beside either.
#[test]
fn the_bind_read_marks_a_holder_s_line_by_its_scan_and_exits_1_for_either_mark() {
    let mapping = "ffff8000-ffff9000 rw-s 00000000 fd:01 12                    /srv/other/nvme7n1";
    for (confirmed, named) in [(true, true), (true, false), (false, true)] {
        let scratch = Tree::new();
        let (sys_root, proc) = roots(&scratch);
        let mut printed = sys(Path::new(&sys_root), &["nvme7n1"]);
        if confirmed {
            let held = task(&proc, "200");
            symlink("/dev/full", held.join("fd/4")).expect("the descriptor is linked");
            printed.push(format!(
                "{CONFIRMED}character special file {} {}/fd/4",
                device("/dev/full").0,
                held.display()
            ));
        }
        if named {
            let mapped = task(&proc, "300");
            fs::write(mapped.join("maps"), format!("{mapping}\n")).expect("the maps is written");
            // The scan of `maps` prints one blank for the run of blanks ahead of the path.
            printed.push(format!(
                "{NAME_ONLY}{}/maps:ffff8000-ffff9000 rw-s 00000000 fd:01 12 /srv/other/nvme7n1",
                mapped.display()
            ));
        }
        let row = format!("confirmed: {confirmed}, named: {named}");
        let ran = bind_read(scratch.path(), &sys_root, &proc, &["nvme7"], HOST);
        assert_eq!(ran.err, "", "{row}");
        assert_eq!(ran.lines(), printed, "{row}");
        assert_eq!(ran.code, Some(1), "{row}");
    }
}

/// Step 2 of the bind runbook routes a holder's line by the mark it starts with, in the words the read
/// prints: its Deviation opens one path with each of the two marks the cases here compare, and its Action
/// and the script's head comment state each mark once.
#[test]
fn the_bind_runbook_s_step_2_routes_a_holder_s_line_by_each_mark_the_read_prints() {
    let runbook = read(RUNBOOK);
    let words = runbook.split_whitespace().collect::<Vec<_>>().join(" ");
    let script = read(SCRIPT);
    for mark in [CONFIRMED, NAME_ONLY] {
        // The Deviation's route, the Action's statement, and the statement of the script's head comment.
        for (text, stated) in [
            (&words, format!("A line that starts `{mark}` shows")),
            (&words, format!("starts `{mark}`:")),
            (&script, format!("`{mark}` starts a line of the scan")),
        ] {
            assert_eq!(text.matches(&stated).count(), 1, "{stated}");
        }
    }
}

/// The words that open step 2's sentence on the stop of a confirmed holder: the step states its read
/// at the stop between the opening of its route of a confirmed line and these.
const STOP: &str = "Stop that process by the procedure of the service it belongs to";

/// The place in `page` of the first run of `mark`'s words that stands with white space between each
/// two, a line's end among it: where a mark of a step's joined text stands on the page as it is
/// written.
fn written(page: &str, mark: &str) -> Option<Range<usize>> {
    let mut words = mark.split(' ');
    let first = words.next()?;
    let rest: Vec<&str> = words.collect();
    page.match_indices(first).find_map(|(start, _)| {
        let mut end = start + first.len();
        for word in &rest {
            let behind = page[end..].trim_start();
            if behind.len() == page.len() - end || !behind.starts_with(word) {
                return None;
            }
            end = page.len() - behind.len() + word.len();
        }
        Some(start..end)
    })
}

/// The words step 2 writes in a read at the stop in the place of a descriptor's entry, of a mapping's
/// entry and, with the blank ahead of it, of the process's number. The case writes a line's own entry
/// and number over them.
const DESCRIPTOR_ENTRY: &str = "/proc/PID/task/TID/fd/N";
const MAPPING_ENTRY: &str = "/proc/PID/map_files/<range>";
const PROCESS: &str = " PID";

/// The service unit that the case takes as the one the operator file names.
const UNIT: &str = "fill-daemon.service";

/// The state a unit's status shows on its `Active:` line where the step permits the stop.
const RUNNING: &str = "active (running)";

/// The reads step 2's Deviation states for the stop of a confirmed holder, each a literal of the
/// runbook: the re-read of a descriptor's entry, the re-read of a mapping's entry, the read of the
/// process's start, whose columns are the process number, the user, the start and the command, and
/// the read of the process's unit.
struct StopReads {
    descriptor: String,
    mapping: String,
    start: String,
    unit: String,
}

impl StopReads {
    /// Takes the four reads from the committed runbook. It fails the case where step 2 lacks the
    /// sentence that opens with [`STOP`] behind its route of a confirmed line, where the step
    /// states one of the reads no times or more than once between the two, and where a read it
    /// takes does not stand between backticks in the same bytes in that passage as the page writes
    /// it: the step's cut reads
    /// each run of white space as one blank, a line's end and a no-break space among them, and the
    /// case runs the page's own bytes. A copy of a read elsewhere on the page does not stand in for
    /// the passage's.
    fn stated() -> Self {
        let runbook = read(RUNBOOK);
        let step = super::step(&runbook, "2", RUNBOOK);
        let route = format!("A line that starts `{CONFIRMED}` shows");
        let Some((stated, _)) = super::behind(&step, &route).split_once(STOP) else {
            panic!("{RUNBOOK}: step 2 has no {STOP:?} behind {route:?}");
        };
        let page = step_span(&runbook, "2").map_or("", |step| &runbook[step]);
        let passage = written(page, &route)
            .map(|route| &page[route.end..])
            .and_then(|behind| written(behind, STOP).map(|stop| &behind[..stop.start]))
            .unwrap_or_else(|| panic!("{RUNBOOK}: step 2 writes no {STOP:?} behind {route:?}"));
        let literal = |opens: &str, ends: &str| {
            let found: Vec<&str> = spans(stated)
                .into_iter()
                .map(|span| stated[span].trim_matches('`'))
                .filter(|each| each.starts_with(opens) && each.ends_with(ends))
                .collect();
            let [one] = found[..] else {
                panic!(
                    "{RUNBOOK}: ahead of the stop of a confirmed holder, step 2 states {} reads \
                     `{opens}...{ends}`",
                    found.len()
                );
            };
            assert!(
                passage.contains(&format!("`{one}`")),
                "{RUNBOOK}: ahead of the stop of a confirmed holder, step 2's read `{one}` does \
                 not stand in those bytes"
            );
            one.to_owned()
        };
        Self {
            descriptor: literal("LC_ALL=C stat -L ", DESCRIPTOR_ENTRY),
            mapping: literal("LC_ALL=C stat -L ", MAPPING_ENTRY),
            start: literal("TZ=UTC0 ps -o pid,user,lstart,args -p", PROCESS),
            unit: literal("systemctl status", PROCESS),
        }
    }
}

/// What a read at the stop leaves the operator to do, in the words of step 2's Deviation.
#[derive(Debug, PartialEq)]
enum Act {
    /// Leave the process as it runs.
    Leave,
    /// Keep the bind blocked.
    Block,
    /// Repeat the step from its start.
    Repeat,
    /// Escalate with the line and the reads.
    Escalate,
    /// Stop the process by the procedure of the named service unit.
    Stop(&'static str),
}

/// What one read at the stop recorded: the type and number its re-read of the entry printed, nothing
/// for a re-read that failed, and the acts its comparison asks, in the step's order.
#[derive(Debug, PartialEq)]
struct Recorded {
    printed: String,
    acts: Vec<Act>,
}

/// The POSIX seconds of the instant that `words` spell as `ps` prints a process's `lstart` in the C
/// locale: a weekday, a month's name, a day, a time of day and a year, read as UTC. It is `None` for
/// words laid out otherwise, for a second the calendar lacks and for a second above 59, which the
/// calendar takes and counts into the minute behind and which neither `date -u` nor `ps` prints. The
/// weekday is not read.
fn instant(words: &[&str]) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let [_, month, day, time, year] = words else {
        return None;
    };
    if time.get(6..).is_none_or(|second| second > "59") {
        return None;
    }
    let month = MONTHS.iter().position(|name| name == month)? + 1;
    posix_seconds(&format!("{year}-{month:02}-{day:0>2} {time}"))
}

/// The time of day that `time` spells on a 12-hour clock in the half of the day that `half` names,
/// as step 2 converts it for its comparison: 12 AM is hour 00, 12 PM is hour 12, and each other PM
/// hour gains 12. It is `None` for a half that is neither `AM` nor `PM` and for an hour that is
/// not two digits from 01 to 12 ahead of a colon.
fn converted(time: &str, half: &str) -> Option<String> {
    let (hour, rest) = time.split_once(':')?;
    let digits = hour.len() == 2 && hour.bytes().all(|byte| byte.is_ascii_digit());
    let hour: u32 = hour
        .parse()
        .ok()
        .filter(|hour| digits && (1..=12).contains(hour))?;
    let hour = match half {
        "AM" => hour % 12,
        "PM" => hour % 12 + 12,
        _ => return None,
    };
    Some(format!("{hour:02}:{rest}"))
}

/// Makes the read at the stop of a confirmed holder as step 2's Deviation states it, on `line`, which
/// the scan by device number printed over the tree `proc`, and on `saved`, the line `date -u` printed
/// ahead of that scan. It runs the step's re-read of the line's entry over the tree: the descriptor's
/// for an entry under the process's `task` and the mapping's for one under its `map_files`, by the
/// entry's path below `proc`. Behind it, in the step's order, it runs the
/// step's reads of the process's unit and of its start with functions in the place of `systemctl`
/// and of `ps`, which answer with the files that `table` holds under the process number they are
/// given. Where `table` holds a successor's row for that number, the function in the place of
/// `systemctl` first puts it in the place of the process's row: the process ends at the unit's read
/// and its number passes to another. No program of the tree makes
/// the step's comparison, so this function makes it for such a line, from the step's sentences, which
/// the word table holds in the runbook. The entry matches where its re-read prints the line's type
/// and number; a re-read that fails prints neither. The process predates the scan where its row's
/// start prints at least two seconds before the saved time, both read in UTC. The saved time is read
/// as `date -u` prints it on a 24-hour clock or on a 12-hour clock, whose hour is converted as the
/// step states; a read that fails
/// prints no row, and a time laid out otherwise, a saved time of another zone among them, gives
/// no difference. Where either fails, the acts are to leave the process, to keep the bind blocked and
/// to repeat the step. Where both hold, the unit's answer, read ahead of the start, is judged: where
/// the first line of that read names
/// [`UNIT`] and the first `Active:` line behind it shows
/// it `active (running)`, the acts are a stop by that unit's procedure
/// and a repeat, and otherwise to leave the process, to keep the bind blocked and to escalate. The
/// read's exit status decides nothing.
fn read_at_the_stop(
    reads: &StopReads,
    proc: &str,
    line: &str,
    saved: &str,
    table: &Path,
) -> Recorded {
    let (pair, entry) = line
        .strip_prefix(CONFIRMED)
        .and_then(|held| held.rsplit_once(' '))
        .unwrap_or_else(|| panic!("{line}: no confirmed line"));
    let below = entry
        .strip_prefix(proc)
        .and_then(|below| below.strip_prefix('/'))
        .unwrap_or_else(|| panic!("{entry}: no entry of a process under {proc}"));
    let mut parts = below.split('/');
    let pid = parts.next().unwrap_or_default();
    let reread = match parts.next() {
        Some("task") => reads.descriptor.replace(DESCRIPTOR_ENTRY, entry),
        Some("map_files") => reads.mapping.replace(MAPPING_ENTRY, entry),
        _ => panic!("{entry}: neither a descriptor's entry nor a mapping's"),
    };
    let printed = shell(&reread, &[], &[]).out.trim_end().to_owned();
    let answered = |stated: &str| {
        let text = format!(
            "ps() {{ all=\"$*\"; cat \"{0}/${{all##* -p }}\"; }}\n\
             systemctl() {{ if [ -e \"{0}/$2.next\" ]; then mv \"{0}/$2.next\" \"{0}/$2\"; fi; \
             cat \"{0}/$2.unit\"; }}\n{1}",
            table.display(),
            stated.replace(PROCESS, &format!(" {pid}"))
        );
        shell(&text, &[], &[]).out
    };
    let status = answered(&reads.unit);
    let rows = answered(&reads.start);
    let started = rows
        .lines()
        .map(|row| row.split_whitespace().collect::<Vec<_>>())
        .find(|row| row.first() == Some(&pid))
        .and_then(|row| row.get(2..7).and_then(instant));
    let scanned = match saved.split_whitespace().collect::<Vec<_>>()[..] {
        [weekday, month, day, time, "UTC", year] => instant(&[weekday, month, day, time, year]),
        [weekday, month, day, time, half, "UTC", year] => {
            converted(time, half).and_then(|time| instant(&[weekday, month, day, &time, year]))
        }
        _ => None,
    };
    let predates = matches!((started, scanned), (Some(start), Some(scan)) if scan - start >= 2);
    let named = |status: &str| {
        let mut lines = status.lines();
        let first = lines.next().unwrap_or_default();
        first.split_whitespace().nth(1) == Some(UNIT)
            && lines
                .find_map(|line| line.trim_start().strip_prefix("Active: "))
                .is_some_and(|state| state.starts_with(RUNNING))
    };
    let acts = if printed != pair || !predates {
        vec![Act::Leave, Act::Block, Act::Repeat]
    } else if named(&status) {
        vec![Act::Stop(UNIT), Act::Repeat]
    } else {
        vec![Act::Leave, Act::Block, Act::Escalate]
    };
    Recorded { printed, acts }
}

/// Step 2's read at the stop asks no stop of a process that it does not show to be the scan's. The
/// case takes the step's four reads from the runbook and makes them for a descriptor and for a
/// mapped device in turn. Process 200 of a tree holds the controller's node, a scan prints its
/// confirmed line, and the time saved ahead of the scan is a value of the case. With the entry as the
/// scan read it and an old start, the comparison records an escalation and no stop under a unit the
/// operator file does not name, whose status reads `active (running)` and holds the named unit's
/// name behind its own, under a service the operator file does not name, shown `active (running)`,
/// and under the named unit where its status reads `deactivating`,
/// `activating` or `active (exited)`, and where it reads `deactivating` and a line of the
/// unit's log below holds the words of a running unit; each of these reads exits 0. The first of these starts stands
/// on the last day of
/// the year before, a day the month before it lacks. Under the named unit shown `active (running)`,
/// with a start in the month before and with one two seconds before the saved time, the comparison
/// records a stop by that unit's procedure, so the read can permit one. Six rows then read a saved
/// time on a 12-hour clock, each expected act worked from the step's sentence on the two 12 o'clock
/// hours: noon written `12:00:00 PM` permits the stop of a start two seconds before it and
/// withholds it from a start one second before it, `01:00:00 PM` permits the stop of a start at
/// 12:59:58, midnight written `12:00:00 AM` withholds the stop from the start at 11:59:58 of
/// that day that noon permits, and a morning hour written `09:00:00 AM` permits the stop of a start
/// two seconds before it and withholds it from a start later in that morning. Then the process, under the named unit and with a start in the
/// month before, ends at the unit's read and its number passes to a successor that started behind
/// the saved time: the unit's read answers with the named unit running, the start's read, made
/// behind it, prints the successor's start, and the comparison records the process left, the bind
/// blocked and a repeat; with the start read ahead of the unit's, the same fixture records a stop.
/// Under the row that permitted
/// the stop, written once more ahead of them, four reads then record the process left, the bind
/// blocked and a repeat: one on a saved
/// time of another zone, one on a saved time whose second is
/// 61, one with the entry linked to another
/// node that the second heading lists, whose pair the re-read prints, and one with the process's
/// directory removed, where the re-read prints nothing. Then the directory is
/// made again with the same task and slot, or the same range, on the same node, and its row gives in
/// turn a start one second before the saved time, one in the saved second, one a second later, one on
/// the next day, one whose clock lacks its seconds and one, on the day before, whose second is 60.
/// For each, the re-read prints the line's type
/// and number and the comparison records the same three acts: the start alone withholds the stop. The
/// last row gives a start behind the saved time under a service the operator file does not name:
/// the unit's answer is judged behind the start, so the row records the same three acts and no
/// escalation. The
/// tree's entries are links to character nodes of the host, so no read here shows a block device;
/// the case runs no `ps` and no `systemctl` of the host and stops no process.
#[test]
fn the_bind_runbook_s_read_at_the_stop_asks_no_stop_of_a_process_it_does_not_show_to_be_the_scan_s()
{
    let reads = StopReads::stated();
    let saved = "Tue Dec  1 12:00:00 UTC 2026";
    let pair = |node: &str| format!("character special file {}", device(node).0);
    let (zero, full) = (pair("/dev/zero"), pair("/dev/full"));
    let recorded = |printed: &str, acts: Vec<Act>| Recorded {
        printed: printed.to_owned(),
        acts,
    };
    let left = || vec![Act::Leave, Act::Block, Act::Repeat];
    let stopped = || vec![Act::Stop(UNIT), Act::Repeat];
    for holder in [Holder::Descriptor, Holder::MappedDevice] {
        let scratch = Tree::new();
        let (sys_root, proc) = roots(&scratch);
        let mut printed = sys(Path::new(&sys_root), &["nvme7n1"]);
        let table = scratch.path().join("ps");
        fs::create_dir(&table).expect("the table of answers is made");
        let row = |started: &str| {
            format!(
                "    PID USER                      STARTED COMMAND\n    200 root     {started} \
                 /usr/sbin/fill-daemon --volume 7\n"
            )
        };
        let answers = |started: &str, unit: &str, state: &str| {
            fs::write(table.join("200"), row(started)).expect("the row is written");
            let status = format!(
                "* {unit} - a unit of the case\n     Loaded: loaded\n     Active: {state} since \
                 Tue 2026-12-01 11:00:00 UTC\n"
            );
            fs::write(table.join("200.unit"), status).expect("the unit's status is written");
        };
        let held = holder.place(&task(&proc, "200"), scratch.path());
        printed.extend(held.iter().cloned());
        let ran = bind_read(scratch.path(), &sys_root, &proc, &["nvme7"], HOST);
        assert_eq!(ran.lines(), printed, "{holder:?}");
        let at_the_stop = |saved: &str| read_at_the_stop(&reads, &proc, &held[0], saved, &table);

        let other = format!("session-7.scope - beside {UNIT}");
        let logged = format!(
            "deactivating (stop-sigterm)\n\nDec 01 11:00:00 host fill-daemon[200]: status\n     \
             Active: {RUNNING}"
        );
        for (started, unit, state) in [
            ("Wed Dec 31 23:59:59 2025", other.as_str(), RUNNING),
            ("Mon Nov 30 23:59:59 2026", "backup.service", RUNNING),
            (
                "Mon Nov 30 23:59:59 2026",
                UNIT,
                "deactivating (stop-sigterm)",
            ),
            ("Mon Nov 30 23:59:59 2026", UNIT, "activating (start)"),
            ("Mon Nov 30 23:59:59 2026", UNIT, "active (exited)"),
            ("Mon Nov 30 23:59:59 2026", UNIT, logged.as_str()),
        ] {
            answers(started, unit, state);
            let escalated = vec![Act::Leave, Act::Block, Act::Escalate];
            assert_eq!(
                at_the_stop(saved),
                recorded(&zero, escalated),
                "{holder:?}, {unit}, {state}"
            );
        }
        for started in ["Mon Nov 30 23:59:59 2026", "Tue Dec  1 11:59:58 2026"] {
            answers(started, UNIT, RUNNING);
            assert_eq!(
                at_the_stop(saved),
                recorded(&zero, stopped()),
                "{holder:?}, {started}"
            );
        }
        for (half, started, acts) in [
            (
                "Tue Dec  1 12:00:00 PM UTC 2026",
                "Tue Dec  1 11:59:58 2026",
                stopped(),
            ),
            (
                "Tue Dec  1 12:00:00 PM UTC 2026",
                "Tue Dec  1 11:59:59 2026",
                left(),
            ),
            (
                "Tue Dec  1 01:00:00 PM UTC 2026",
                "Tue Dec  1 12:59:58 2026",
                stopped(),
            ),
            (
                "Tue Dec  1 12:00:00 AM UTC 2026",
                "Tue Dec  1 11:59:58 2026",
                left(),
            ),
            (
                "Tue Dec  1 09:00:00 AM UTC 2026",
                "Tue Dec  1 08:59:58 2026",
                stopped(),
            ),
            (
                "Tue Dec  1 09:00:00 AM UTC 2026",
                "Tue Dec  1 09:30:00 2026",
                left(),
            ),
        ] {
            answers(started, UNIT, RUNNING);
            assert_eq!(
                at_the_stop(half),
                recorded(&zero, acts),
                "{holder:?}, {half}, {started}"
            );
        }

        answers("Mon Nov 30 23:59:59 2026", UNIT, RUNNING);
        fs::write(table.join("200.next"), row("Tue Dec  1 12:00:30 2026"))
            .expect("the successor's row is written");
        assert_eq!(
            at_the_stop(saved),
            recorded(&zero, left()),
            "{holder:?}, the number passes to a successor at the unit's read"
        );

        answers("Tue Dec  1 11:59:58 2026", UNIT, RUNNING);
        for unread in [
            "Tue Dec  1 13:00:00 CET 2026",
            "Tue Dec  1 11:59:61 UTC 2026",
        ] {
            assert_eq!(
                at_the_stop(unread),
                recorded(&zero, left()),
                "{holder:?}, {unread}"
            );
        }
        let entry = held[0].rsplit_once(' ').expect("a line names its entry").1;
        fs::remove_file(entry).expect("the entry is removed");
        symlink("/dev/full", entry).expect("the entry is linked to another node");
        assert_eq!(at_the_stop(saved), recorded(&full, left()), "{holder:?}");
        fs::remove_dir_all(format!("{proc}/200")).expect("the process's directory is removed");
        assert_eq!(at_the_stop(saved), recorded("", left()), "{holder:?}");

        holder.place(&task(&proc, "200"), scratch.path());
        for (started, unit) in [
            ("Tue Dec  1 11:59:59 2026", UNIT),
            ("Tue Dec  1 12:00:00 2026", UNIT),
            ("Tue Dec  1 12:00:01 2026", UNIT),
            ("Wed Dec  2 00:00:00 2026", UNIT),
            ("Mon Nov 30 23:59 2026", UNIT),
            ("Mon Nov 30 23:59:60 2026", UNIT),
            ("Tue Dec  1 12:00:01 2026", "backup.service"),
        ] {
            answers(started, unit, RUNNING);
            assert_eq!(
                at_the_stop(saved),
                recorded(&zero, left()),
                "{holder:?}, {started}, {unit}"
            );
        }
    }
}

/// A row of a name's case: what it shows, the namespaces the controller lists, the script's arguments,
/// and the words of the refusal, or `None` where the script reads.
type Named<'a> = (&'a str, &'a [&'a str], &'a [&'a str], Option<&'a str>);

/// The scans look for the names and numbers of one namespace. A name that resolves to none, or to more
/// than one, would have them look for nothing or for another device, and a read that then printed no
/// line would pass for a volume it never looked at. The script exits 2 ahead of its headings for such a
/// name, with one line on standard error, and for a namespace or a controller whose device number
/// cannot be read.
#[test]
fn the_bind_read_reads_nothing_for_a_name_that_is_no_controller_with_one_namespace() {
    let usage = "usage: bind-holders.sh CONTROLLER|NAMESPACE";
    let name = "is no controller name";
    let two = "controller nvme7 lists 2 namespaces, not 1";
    let one: &[&str] = &["nvme7n1"];
    let both: &[&str] = &["nvme7n1", "nvme7n2"];
    let rows: [Named<'_>; 12] = [
        ("the controller", one, &["nvme7"], None),
        ("the namespace", one, &["nvme7n1"], None),
        ("no argument", one, &[], Some(usage)),
        ("two arguments", one, &["nvme7", "nvme7n1"], Some(usage)),
        ("a partition", one, &["nvme7n1p1"], Some(name)),
        ("a pattern", one, &["nvme7|x"], Some(name)),
        (
            "two names in one argument",
            one,
            &["nvme7\nnvme7"],
            Some(name),
        ),
        (
            "another controller",
            one,
            &["nvme8"],
            Some("class/nvme/nvme8 is no controller of this host"),
        ),
        (
            "a namespace the controller does not list",
            one,
            &["nvme7n2"],
            Some("controller nvme7 lists namespace nvme7n1, not nvme7n2"),
        ),
        (
            "a controller with two namespaces",
            both,
            &["nvme7"],
            Some(two),
        ),
        (
            "a namespace of a controller with two",
            both,
            &["nvme7n1"],
            Some(two),
        ),
        (
            "a controller with no namespace",
            &[],
            &["nvme7"],
            Some("controller nvme7 lists 0 namespaces, not 1"),
        ),
    ];
    for (row, namespaces, arguments, reason) in rows {
        let scratch = Tree::new();
        let (sys_root, proc) = roots(&scratch);
        let headings = sys(Path::new(&sys_root), namespaces);
        fs::create_dir(&proc).expect("the process table is made");
        let ran = bind_read(scratch.path(), &sys_root, &proc, arguments, HOST);
        match reason {
            None => {
                assert_eq!((ran.code, ran.err.as_str()), (Some(0), ""), "{row}");
                assert_eq!(ran.lines(), headings, "{row}");
            }
            Some(reason) => {
                assert_eq!((ran.code, ran.out.as_str()), (Some(2), ""), "{row}");
                assert_eq!(ran.err.lines().count(), 1, "{row}: {}", ran.err);
                assert!(
                    ran.err.starts_with("bind-holders.sh: "),
                    "{row}: {}",
                    ran.err
                );
                assert!(ran.err.contains(reason), "{row}: {}", ran.err);
            }
        }
    }
    for (node, reason) in [
        ("block/nvme7n1/dev", "block/nvme7n1/dev cannot be read"),
        (
            "class/nvme/nvme7/dev",
            "class/nvme/nvme7/dev cannot be read",
        ),
    ] {
        let scratch = Tree::new();
        let (sys_root, proc) = roots(&scratch);
        sys(Path::new(&sys_root), &["nvme7n1"]);
        fs::remove_file(format!("{sys_root}/{node}")).expect("the device number is removed");
        fs::create_dir(&proc).expect("the process table is made");
        let ran = bind_read(scratch.path(), &sys_root, &proc, &["nvme7"], HOST);
        assert_eq!((ran.code, ran.out.as_str()), (Some(2), ""), "{node}");
        assert!(ran.err.contains(reason), "{node}: {}", ran.err);
    }
}

/// The scans read the script's own view of the process table. In another PID namespace than the initial
/// one the kernel lists that namespace's processes alone, and on a `/proc` that hides processes it lists
/// no entry for one the caller may not trace: another user than root, a user of another user namespace
/// and a root without `CAP_SYS_PTRACE` may not. A holder that is not listed gives no error, so the read
/// would print no line and exit 0 beside it. A mapping's entry under `map_files` is a link that the
/// kernel lets a caller follow only with `CAP_SYS_ADMIN` or `CAP_CHECKPOINT_RESTORE`, so for a root with
/// neither the scan's `stat -L` would print an error for each mapped file and the read could not exit 0.
/// The script exits 2 ahead of every read of sysfs for such a caller, here on a tree whose controller it
/// would otherwise read, with process 200 holding the controller's node by a descriptor and by a
/// mapping: a refusal stands ahead of a scan that has both lines to print. `CAP_SYS_PTRACE` is bit 19
/// of `CapEff`, `CAP_SYS_ADMIN` bit 21 and `CAP_CHECKPOINT_RESTORE` bit 40. The last run answers none of
/// the script's reads: a tree stands in for `/proc`, so for root the read of the PID namespace finds no
/// link.
#[test]
fn the_bind_read_reads_nothing_as_another_user_than_root_or_in_another_pid_namespace() {
    let pid = "must run in the host's PID namespace";
    let user = "must run in the host's user namespace";
    let traces = "must hold CAP_SYS_PTRACE";
    let follows = "must hold CAP_SYS_ADMIN or CAP_CHECKPOINT_RESTORE";
    let root = "must run as root";
    let foreign = Some("pid:[4026532345]");
    let capabilities = |set| Access {
        capabilities: set,
        ..HOST
    };
    let rows: [(&str, Access<'_>, Option<&str>); 16] = [
        (
            "root in the initial namespaces with every capability",
            HOST,
            None,
        ),
        (
            "root with CAP_SYS_PTRACE and CAP_SYS_ADMIN",
            capabilities(Some("0000000000280000")),
            None,
        ),
        (
            "root with CAP_SYS_PTRACE and CAP_CHECKPOINT_RESTORE",
            capabilities(Some("0000010000080000")),
            None,
        ),
        (
            "root with CAP_SYS_PTRACE alone",
            capabilities(Some("0000000000080000")),
            Some(follows),
        ),
        (
            "root with every capability but CAP_SYS_ADMIN and CAP_CHECKPOINT_RESTORE",
            capabilities(Some("000000ffffdfffff")),
            Some(follows),
        ),
        (
            "another user",
            Access {
                user: "1001",
                ..HOST
            },
            Some(root),
        ),
        (
            "another user in another PID namespace",
            Access {
                user: "1001",
                namespace: foreign,
                ..HOST
            },
            Some(root),
        ),
        ("no user", Access { user: "", ..HOST }, Some(root)),
        (
            "root in another PID namespace",
            Access {
                namespace: foreign,
                ..HOST
            },
            Some(pid),
        ),
        (
            "root where the PID namespace cannot be read",
            Access {
                namespace: None,
                ..HOST
            },
            Some(pid),
        ),
        (
            "root in another user namespace",
            Access {
                user_namespace: Some("user:[4026532346]"),
                ..HOST
            },
            Some(user),
        ),
        (
            "root where the user namespace cannot be read",
            Access {
                user_namespace: None,
                ..HOST
            },
            Some(user),
        ),
        (
            "root with every capability but CAP_SYS_PTRACE",
            capabilities(Some("000001fffff7ffff")),
            Some(traces),
        ),
        (
            "root with no capability",
            capabilities(Some("0000000000000000")),
            Some(traces),
        ),
        (
            "root where the capabilities cannot be read",
            capabilities(None),
            Some(traces),
        ),
        (
            "root where the capabilities are no number",
            capabilities(Some("80000; echo")),
            Some(traces),
        ),
    ];
    for (row, access, reason) in rows {
        let scratch = Tree::new();
        let (sys_root, proc) = roots(&scratch);
        let headings = sys(Path::new(&sys_root), &["nvme7n1"]);
        let held = task(&proc, "200");
        symlink("/dev/zero", held.join("fd/4")).expect("the descriptor is linked");
        let mappings = Path::new(&proc).join("200/map_files");
        fs::create_dir(&mappings).expect("the mappings are made");
        symlink("/dev/zero", mappings.join("ffff8000-ffff9000")).expect("the mapping is linked");
        let ran = bind_read(scratch.path(), &sys_root, &proc, &["nvme7"], access);
        match reason {
            None => {
                let zero = device("/dev/zero").0;
                let lines = [
                    format!(
                        "{CONFIRMED}character special file {zero} {}/fd/4",
                        held.display()
                    ),
                    format!(
                        "{CONFIRMED}character special file {zero} {}/ffff8000-ffff9000",
                        mappings.display()
                    ),
                ];
                assert_eq!((ran.code, ran.err.as_str()), (Some(1), ""), "{row}");
                let printed: Vec<String> = headings.into_iter().chain(lines).collect();
                assert_eq!(ran.lines(), printed, "{row}");
            }
            Some(reason) => {
                assert_eq!(
                    (ran.code, ran.out.as_str(), ran.err.as_str()),
                    (Some(2), "", format!("bind-holders.sh: {reason}\n").as_str()),
                    "{row}"
                );
            }
        }
    }
    let scratch = Tree::new();
    let (sys_root, proc) = roots(&scratch);
    sys(Path::new(&sys_root), &["nvme7n1"]);
    fs::create_dir(&proc).expect("the process table is made");
    let own = Access { own: true, ..HOST };
    let ran = bind_read(scratch.path(), &sys_root, &proc, &["nvme7"], own);
    assert_eq!((ran.code, ran.out.as_str()), (Some(2), ""));
    // SAFETY: `geteuid` takes no argument and cannot fail.
    let told = if unsafe { libc::geteuid() } == 0 {
        pid
    } else {
        root
    };
    assert_eq!(
        ran.err.lines().last(),
        Some(format!("bind-holders.sh: {told}").as_str())
    );
}

/// The refusal a row of the mount table's case expects.
#[derive(Clone, Copy)]
enum Unshown {
    Unread,
    Proc,
    Hidden,
    Sys,
    Covered,
}

/// The scans read `/proc` and `/sys` as the caller's mount namespace shows them, and a root in the
/// initial PID and user namespaces can stand in a mount namespace of its own, where a mount over a
/// process's directory hides that process with no error. The script reads the mount table ahead of
/// every scan and exits 2, with one line and nothing on standard output, unless the table names `/proc`
/// once and as procfs with no `hidepid`, `/sys` once and as sysfs, and no mount at or inside a process's
/// directory or the block, class or devices tree of `/sys`. Each row's tree holds process 200 with the
/// controller's node open, so a refusal stands ahead of a scan that has a line to print. A mount below
/// `/proc` that is no process's directory and one at a name that only starts as a process number refuse
/// nothing. The case rewrites the two roots in the script's text, its refusals among them, so a refusal
/// names the row's own trees.
#[test]
fn the_bind_read_reads_nothing_where_the_mount_table_does_not_show_the_host_s_two_trees() {
    let rows = [
        (Table::Plain, None),
        (Table::Beside, None),
        (Table::Hidden, Some(Unshown::Hidden)),
        (Table::HiddenLast, Some(Unshown::Hidden)),
        (Table::AtProcess, Some(Unshown::Covered)),
        (Table::InsideProcess, Some(Unshown::Covered)),
        (Table::OtherAtProc, Some(Unshown::Proc)),
        (Table::SecondOverProc, Some(Unshown::Proc)),
        (Table::AtClass, Some(Unshown::Covered)),
        (Table::InsideBlock, Some(Unshown::Covered)),
        (Table::DoubledSys, Some(Unshown::Sys)),
        (Table::Absent, Some(Unshown::Unread)),
    ];
    for (table, refusal) in rows {
        let scratch = Tree::new();
        let (sys_root, proc) = roots(&scratch);
        let headings = sys(Path::new(&sys_root), &["nvme7n1"]);
        let held = task(&proc, "200");
        symlink("/dev/zero", held.join("fd/4")).expect("the descriptor is linked");
        let access = Access { table, ..HOST };
        let ran = bind_read(scratch.path(), &sys_root, &proc, &["nvme7"], access);
        let Some(refusal) = refusal else {
            let line = format!(
                "{CONFIRMED}character special file {} {}/fd/4",
                device("/dev/zero").0,
                held.display()
            );
            assert_eq!((ran.code, ran.err.as_str()), (Some(1), ""), "{table:?}");
            let printed: Vec<String> = headings.into_iter().chain([line]).collect();
            assert_eq!(ran.lines(), printed, "{table:?}");
            continue;
        };
        let reason = match refusal {
            Unshown::Unread => "cannot read the mount table".to_owned(),
            Unshown::Proc => format!("the mount table must name {proc} once, as procfs"),
            Unshown::Hidden => format!("{proc} must be mounted without hidepid"),
            Unshown::Sys => format!("the mount table must name {sys_root} once, as sysfs"),
            Unshown::Covered => format!(
                "no mount may stand at or inside a process's directory or the block, class or devices \
                 tree of {sys_root}"
            ),
        };
        assert_eq!(
            (ran.code, ran.out.as_str(), ran.err.as_str()),
            (Some(2), "", format!("bind-holders.sh: {reason}\n").as_str()),
            "{table:?}"
        );
    }
}

/// The scans of descriptors and of `map_files` compare device numbers. A partition or a character device
/// that sysfs lists while its `dev` cannot be read would be looked for by name alone, and a process that
/// holds it by a descriptor would print no line. Process 200 holds the node whose number the namespace's
/// character device carries: with that device's `dev` gone the read would exit 0 beside it, so the
/// script exits 2 ahead of its headings. A `dev` that is a directory cannot be read by root either.
#[test]
fn the_bind_read_reads_nothing_where_a_node_it_looks_for_has_no_device_number_it_could_read() {
    for node in ["block/nvme7n1/nvme7n1p1", "class/nvme/nvme7/ng7n1"] {
        for directory in [false, true] {
            let scratch = Tree::new();
            let (sys_root, proc) = roots(&scratch);
            sys(Path::new(&sys_root), &["nvme7n1"]);
            let number = format!("{sys_root}/{node}/dev");
            fs::remove_file(&number).expect("the device number is removed");
            if directory {
                fs::create_dir(&number).expect("the directory is made");
            }
            let held = task(&proc, "200");
            symlink("/dev/full", held.join("fd/4")).expect("the descriptor is linked");
            let ran = bind_read(scratch.path(), &sys_root, &proc, &["nvme7"], HOST);
            assert_eq!(
                (ran.code, ran.out.as_str(), ran.err.as_str()),
                (
                    Some(2),
                    "",
                    "bind-holders.sh: of the nodes nvme7n1|nvme7n1p1|nvme7|ng7n1, 3 have a device \
                     number that could be read\n"
                ),
                "{node}, a directory: {directory}"
            );
        }
    }
}

/// The script tests that the two `dev` files of the namespace and of the controller can be read, and
/// then reads the names and the device numbers it looks for. A device that leaves between the two
/// leaves both lists empty, and their counts agree at 0. The scan by device number for an empty set
/// would match every line: `grep -F` with no pattern text prints each descriptor and each mapping of the
/// process table, with the mark of a confirmed holder. So the script exits 2 ahead of its headings. The
/// case has the nodes leave at the script's first read of a device number: a function ahead of the
/// script's text stands in for `cat`, moves the block tree and the class tree away at that read, and
/// then runs the host's `cat`. Process 200 holds `/dev/null` by a descriptor, a device the read does not
/// look for: a scan for an empty set would print it as a confirmed holder and exit 1.
#[test]
fn the_bind_read_reads_nothing_where_the_device_leaves_ahead_of_its_names_and_numbers() {
    let scratch = Tree::new();
    let (sys_root, proc) = roots(&scratch);
    sys(Path::new(&sys_root), &["nvme7n1"]);
    let held = task(&proc, "200");
    symlink("/dev/null", held.join("fd/4")).expect("the descriptor is linked");
    let leaves = format!(
        "cat() {{\n  case $1 in {sys_root}/block/*/dev)\n    mv {sys_root}/block {sys_root}/block.left && \
         mv {sys_root}/class {sys_root}/class.left ;;\n  esac\n  command cat \"$@\"\n}}\n"
    );
    let ran = bind_read_behind(
        &leaves,
        scratch.path(),
        &sys_root,
        &proc,
        &["nvme7"],
        HOST,
        &[],
    );
    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (
            Some(2),
            "",
            "bind-holders.sh: no node of nvme7n1 and nvme7 has a device number that could be read\n"
        )
    );
    let left = |tree: &str| {
        !Path::new(&sys_root).join(tree).exists()
            && Path::new(&sys_root).join(format!("{tree}.left")).is_dir()
    };
    assert!(
        left("block") && left("class"),
        "both trees left at the script's first read of a device number"
    );
}

/// One page of a file, mapped shared. Dropping it removes the mapping.
struct Mapped(*mut libc::c_void);

impl Mapped {
    const LENGTH: usize = 4096;

    /// Maps the first page of `file`, which holds at least a page.
    fn of(file: &File) -> Self {
        // SAFETY: the kernel chooses the address, the descriptor is open for reading and writing on
        // a file of at least `LENGTH` bytes, and the result is compared with `MAP_FAILED` before use.
        let address = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                Self::LENGTH,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        assert_ne!(
            address,
            libc::MAP_FAILED,
            "{}",
            std::io::Error::last_os_error()
        );
        Self(address)
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: `self.0` is the address of a mapping of `LENGTH` bytes that `of` made and that no
        // reference points into.
        unsafe { libc::munmap(self.0, Self::LENGTH) };
    }
}

/// A ring that holds `file` registered as its one file, or the error where the host allows no ring.
fn ring(file: &File) -> Result<OwnedFd, std::io::Error> {
    // The kernel's `struct io_uring_params` is 120 bytes, which a ring's setup reads and fills.
    let mut parameters = [0u64; 15];
    // SAFETY: `parameters` is a zeroed, writable, 8-byte-aligned buffer of the 120 bytes the call
    // reads and fills, and it outlives the call.
    let ring = unsafe { libc::syscall(libc::SYS_io_uring_setup, 1u32, parameters.as_mut_ptr()) };
    if ring < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let ring = i32::try_from(ring).expect("a descriptor fits an int");
    // SAFETY: the call returned `ring` as a new descriptor, which this value alone owns.
    let ring = unsafe { OwnedFd::from_raw_fd(ring) };
    let files = [file.as_raw_fd()];
    // Operation 2 registers files.
    // SAFETY: `files` holds one open descriptor, the count names that one entry, and the array
    // outlives the call.
    let registered = unsafe {
        libc::syscall(
            libc::SYS_io_uring_register,
            ring.as_raw_fd(),
            2u32,
            files.as_ptr(),
            1u32,
        )
    };
    if registered < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(ring)
}

/// One read of the host's own `/proc`, and what the test process held while the read ran.
struct Live {
    headings: Vec<String>,
    ran: Ran,
    /// `/proc/PID/task/PID`, the directory of the test process's first thread.
    first: String,
    /// The number of the test process's descriptor on `/dev/zero`.
    descriptor: i32,
    /// The resolved path of the regular file named as the namespace.
    named: String,
    /// The number of the ring's descriptor, or the error where the host allows no ring.
    ring: Result<i32, String>,
}

/// The kernel's own listings, read from the host's `/proc` once for the cases that read its lines. The
/// test process holds `/dev/zero` by a descriptor while the tree read as sysfs gives the controller
/// that node's device number. It has mapped a regular file named as the namespace and closed its
/// descriptor, and it has registered that file with a ring and closed its descriptor, where the host
/// allows a ring. No block device is opened, so the read shows a holder of a character device by its
/// number and holders of a regular file by its name, and no holder of a namespace. A run by another
/// user than root also prints the errors of what that user may not read, so no case here shows a live
/// read that exits 0.
static LIVE: LazyLock<Live> = LazyLock::new(|| {
    let scratch = Tree::new();
    let (sys_root, _) = roots(&scratch);
    let headings = sys(Path::new(&sys_root), &["nvme7n1"]);
    // The kernel's `maps` line carries the mapped file's resolved path.
    let named = fs::canonicalize(scratch.path())
        .expect("the scratch path resolves")
        .join("nvme7n1");
    fs::write(&named, [0u8; Mapped::LENGTH]).expect("the named file is written");
    let named = named
        .to_str()
        .expect("the scratch path is UTF-8")
        .to_owned();
    let zero = File::open("/dev/zero").expect("/dev/zero opens");
    let open = || {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(&named)
            .expect("the named file opens")
    };
    let mapped = {
        let file = open();
        Mapped::of(&file)
    };
    let ring = {
        let file = open();
        ring(&file)
    };
    let ran = bind_read(scratch.path(), &sys_root, "/proc", &["nvme7"], HOST);
    drop(mapped);
    let pid = std::process::id();
    Live {
        headings,
        ran,
        first: format!("/proc/{pid}/task/{pid}"),
        descriptor: zero.as_raw_fd(),
        ring: ring
            .as_ref()
            .map(AsRawFd::as_raw_fd)
            .map_err(ToString::to_string),
        named,
    }
});

/// The read of the host's own `/proc` prints its two headings and exits 1 with nothing on standard
/// error. It prints the test process's descriptor on `/dev/zero` once for the process's first thread,
/// behind [`CONFIRMED`] and by that descriptor's own number, which holds beside the descriptors of other
/// cases of the same process. It prints the mapping of the file named as the namespace once for that
/// thread, behind [`NAME_ONLY`], with the file's resolved path as a scan by name prints it.
#[test]
fn the_bind_read_prints_a_live_process_that_holds_by_descriptor_and_by_mapping_alone() {
    let live = &*LIVE;
    let lines = live.ran.lines();
    assert_eq!(lines[..2], live.headings[..]);
    assert_eq!((live.ran.code, live.ran.err.as_str()), (Some(1), ""));
    let descriptor = format!(
        "{CONFIRMED}character special file {} {}/fd/{}",
        device("/dev/zero").0,
        live.first,
        live.descriptor
    );
    assert_eq!(
        lines.iter().filter(|line| **line == descriptor).count(),
        1,
        "{descriptor}"
    );
    // The kernel prints the resolved path, which can hold a byte the scratch path's own check did not
    // see, and writes a line feed of it as `\012`: the pattern takes the path as the kernel writes it
    // and as the scan then prints it.
    let mapping = regex::Regex::new(&format!(
        "^{NAME_ONLY}{}/maps:[0-9a-f]+-[0-9a-f]+ rw-s .* {}$",
        live.first,
        regex::escape(&printable(&live.named.replace('\n', "\\012")))
    ))
    .expect("the pattern compiles");
    let mappings: Vec<&&str> = lines.iter().filter(|line| mapping.is_match(line)).collect();
    assert_eq!(mappings.len(), 1, "{mappings:?}");
}

/// What the ring's case prints where the host allows no ring, ahead of the host's error.
const SKIPPED_WITHOUT_A_RING: &str = "skipped: the line of a ring's registered file needs a host that allows a ring, and this host \
     allows none";

/// The read of the host's own `/proc` prints the file that the test process's ring holds registered,
/// once for the process's first thread and behind [`NAME_ONLY`]. Where the host allows no ring the case
/// prints [`SKIPPED_WITHOUT_A_RING`] and reads no line.
#[test]
fn the_bind_read_prints_a_live_process_whose_ring_holds_a_file_registered() {
    let live = &*LIVE;
    let ring = match &live.ring {
        Ok(ring) => ring,
        Err(error) => {
            println!("{SKIPPED_WITHOUT_A_RING}: {error}");
            return;
        }
    };
    let lines = live.ran.lines();
    let registered = regex::Regex::new(&format!(
        "^{NAME_ONLY}{}/fdinfo/{ring}: +0: (.*/)?nvme7n1$",
        live.first
    ))
    .expect("the pattern compiles");
    let listed: Vec<&&str> = lines
        .iter()
        .filter(|line| registered.is_match(line))
        .collect();
    assert_eq!(listed.len(), 1, "{listed:?}");
}
