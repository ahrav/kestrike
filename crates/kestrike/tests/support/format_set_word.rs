//! What a program's word `format-set` owes, for the case of each program beside the inspector that has the
//! word. A test target includes this file by path and gives [`printed_set`] the program it built.
//! The helper creates directories under `scratch::temp_base()`. The test target defines `scratch`,
//! `local_fs` and `file_size_limit` at its crate root. The child-side setup of each run under a file size
//! limit is `capped` of `file_size_limit.rs`, so both format helpers share one ([`run_limited`]).

use std::fs::{self, File};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// The name [`printed_set`] starts its program under: the path of the shell, a file of the host that is no
/// program of this workspace, which [`at_the_file_size_limit`] starts as well.
const CALLED: &str = "/bin/sh";

/// The file size limit under which [`printed_set`] reads the first bytes of the word's line on standard
/// error: fewer bytes than the line of any program holds.
const CUT: u64 = 16;

/// The family rows of the set this build declares, written here from the set's own ranges: one row
/// for each family in the set's order, the family by its variant's name, the read range ahead of the write
/// range.
pub fn declared_rows() -> String {
    let set = kestrike::failover::rollout::FormatSet::current();
    let row = |family: &kestrike::failover::rollout::Family| {
        let versions = set.versions(*family);
        let ((read_low, read_high), (write_low, write_high)) = (versions.reads, versions.writes);
        format!("family={family:?} reads={read_low}-{read_high} writes={write_low}-{write_high}\n")
    };
    kestrike::failover::rollout::Family::ALL
        .iter()
        .map(row)
        .collect()
}

/// `hashed` returns the host `sha256sum` digest of `file` from its current offset through EOF as 64
/// lowercase hexadecimal digits. The program is no code of this workspace, so the digest a program prints is
/// held to another implementation than the one that made it. It starts in a directory of the helper's own,
/// which holds no entry behind it ([`left_empty`]).
fn hashed(file: File) -> String {
    let started = working_directory();
    let output = Command::new("sha256sum")
        .current_dir(&started)
        .stdin(file)
        .output()
        .unwrap_or_else(|error| panic!("premise: sha256sum starts: {error}"));
    left_empty(&started, "sha256sum");
    fs::remove_dir(&started).unwrap();
    assert!(output.status.success(), "premise: {output:?}");
    let line = String::from_utf8(output.stdout).unwrap();
    line.split(' ').next().unwrap().to_owned()
}

/// A new, empty directory of a helper's own, closed to other users, under the scratch base that
/// `crate::scratch` checks for the case's effective user: each directory above it is root's or that user's.
pub fn working_directory() -> PathBuf {
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    crate::scratch::own_dir(&crate::scratch::temp_base(owner), "format-set-word", 0o700)
}

/// Prints `not run: ` and `reason` on standard error for a case whose premise fails.
///
/// # Panics
///
/// When `KESTRIKE_REQUIRE_BODY` is set.
pub fn not_run(reason: &str) {
    assert!(
        std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
        "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
    );
    eprintln!("not run: {reason}");
}

/// Holds `dir`, the working directory of the start `what`, which has just ended, to holding no entry.
pub fn left_empty(dir: &Path, what: &str) {
    let left: Vec<_> = (fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(
        left.is_empty(),
        "{what} left {left:?} in its working directory {dir:?}"
    );
}

/// The run of `command` in `dir` under a file size limit of `bytes`, with an empty environment and no standard
/// input: a control shell and a limited program alike. Between fork and exec the child sets that limit, the
/// default action of the limit's signal, that signal unblocked and a core limit of zero (`capped`), so a test
/// runner that ignores or blocks the signal hands neither to the child, and a child the signal ends leaves no
/// core file in `dir`. `dir` holds no entry behind the run ([`left_empty`]).
pub fn run_limited(command: &mut Command, dir: &Path, bytes: u64) -> Output {
    let command = command.env_clear().current_dir(dir).stdin(Stdio::null());
    let output = crate::file_size_limit::capped(&mut *command, bytes)
        .output()
        .unwrap();
    left_empty(dir, &format!("{command:?}"));
    output
}

/// A regular file of no name, open for reading and writing, in the directory `dir`: created under a name that
/// the call alone makes, which fails where the name stands, and unlinked while the descriptor is held. `dir`
/// holds no entry of it behind the call, and its file system need not take an open of a file with no name.
pub fn nameless(dir: &Path) -> File {
    let path = dir.join("nameless");
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    fs::remove_file(&path).unwrap();
    file
}

/// Starts `program` with the word on a standard output that is a regular file under a file size limit of
/// `bytes`, and returns the run, the bytes its file holds behind it, and the limit a control met. Each file
/// has no name ([`nameless`]), in the directory `dir`, where both children start ([`run_limited`]). The control is a shell that
/// runs `write`, a command that attempts to pass the limit on a file of its own: it ends by the limit's
/// signal, and that file's length is the limit it met.
fn at_the_file_size_limit(
    dir: &Path,
    program: &Path,
    bytes: u64,
    write: &str,
) -> (Output, Vec<u8>, u64) {
    let (probe, mut file) = (nameless(dir), nameless(dir));
    let mut control = Command::new(CALLED);
    control
        .args(["-c", write])
        .stdout(probe.try_clone().unwrap());
    let premise = run_limited(&mut control, dir, bytes);
    assert_eq!(
        premise.status.signal(),
        Some(libc::SIGXFSZ),
        "premise: a write at the limit ends a process by the limit's signal: {premise:?}"
    );
    let mut word = Command::new(program);
    word.arg("format-set").stdout(file.try_clone().unwrap());
    let output = run_limited(&mut word, dir, bytes);
    let mut held = Vec::new();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.read_to_end(&mut held).unwrap();
    (output, held, probe.metadata().unwrap().len())
}

/// The write end of a pipe whose read end is closed. A child that another case forks while both ends are
/// open holds a copy of the read end until its `execve`, so the helper waits until the kernel reports the
/// write end as one with no reader, for at most ten seconds, and a probe write then fails with `EPIPE`.
fn closed_pipe() -> File {
    let (reader, writer) = std::io::pipe().expect("premise: a pipe");
    drop(reader);
    let mut writer = File::from(std::os::fd::OwnedFd::from(writer));
    let mut end = libc::pollfd {
        fd: writer.as_raw_fd(),
        events: 0,
        revents: 0,
    };
    // SAFETY: `end` is one initialized `pollfd`, which outlives the call.
    let reported = unsafe { libc::poll(&raw mut end, 1, 10_000) };
    assert!(
        reported == 1 && end.revents & libc::POLLERR != 0,
        "premise: the pipe's read end stayed open for ten seconds"
    );
    let refusal = writer.write(b"x").map_err(|refusal| refusal.raw_os_error());
    assert_eq!(
        refusal,
        Err(Some(libc::EPIPE)),
        "premise: a pipe whose reader has gone"
    );
    writer
}

/// Starts `program` with the one word `format-set`, an empty environment and no standard input, and holds the
/// run to the word's contract: exit status 0, nothing on standard error, and on standard output the form
/// line, the digest line with the SHA-256 of `program`'s own file, as [`hashed`] gives it, and the rows of
/// the set this build declares, with nothing behind them. A program that printed another file's digest, in
/// the same 64 digits, fails the comparison. The run is started under the name [`CALLED`], the path of
/// another program of the host, in the place of `program`'s own path: a word that read the digest of the
/// file it was called by, and not of the file the kernel started, prints that program's digest and fails the
/// comparison as well. The reader of one set takes the text back as that digest and
/// that set. Five further runs, on a standard output that takes no set whole, are each held to exit status 2
/// and the line `<name>: format-set: writing the answer: ` with the kernel's error: a descriptor opened for
/// reading alone, where a program that printed through the process's own handle, which reports such a write
/// as done, would end 0; a device that takes no byte; a pipe whose reader has gone, where a writer that took
/// the refused write for a written set would end 0 and one that named no cause would print a shorter line;
/// a regular file at the process's file size limit,
/// where a word that kept the limit's signal at its default disposition would end by the signal, with no
/// status; and a regular file whose size limit, 512 bytes, lies inside the set, which then holds the set's
/// first bytes up to the limit and nothing else: a word that took the count of one `write` for the whole set
/// would end 0 there, behind a set that is cut short. One more run starts with standard output closed: the
/// runtime opens the null device in its place, which takes the set, so the run ends 0 with nothing on
/// standard error. The run on the descriptor opened for reading alone is made once more with a standard
/// error that is a regular file whose size limit, [`CUT`] bytes, lies inside the word's line: it ends 2 and
/// the file holds the line's first [`CUT`] bytes and no other, so a line that its stream takes in part
/// leaves that part and is no line of no byte. The runs with a working directory start in
/// [`working_directory`], which holds no entry behind each of them ([`left_empty`]): a word that made a file
/// beside its set fails there. Returns the set's text.
pub fn printed_set(program: &Path, name: &str) -> String {
    let dir = working_directory();
    let run = |unwritable: Option<File>| {
        let mut command = Command::new(program);
        command
            .arg0(CALLED)
            .env_clear()
            .current_dir(&dir)
            .arg("format-set")
            .stdin(Stdio::null());
        if let Some(unwritable) = unwritable {
            command.stdout(unwritable);
        }
        let output = command.output().unwrap();
        left_empty(&dir, &format!("{command:?}"));
        output
    };
    let unwritten = run(Some(File::open(program).unwrap()));
    let full = fs::OpenOptions::new().write(true).open("/dev/full");
    let full = run(Some(full.unwrap()));
    let broken = run(Some(closed_pipe()));
    let mut closed = Command::new(program);
    closed
        .arg0(CALLED)
        .env_clear()
        .current_dir(&dir)
        .arg("format-set")
        .stdin(Stdio::null());
    // SAFETY: The hook calls the async-signal-safe `close` between fork and exec.
    unsafe {
        closed.pre_exec(|| match libc::close(1) {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        });
    }
    let closed = closed.output().unwrap();
    left_empty(&dir, "the word on a standard output closed at the start");
    let (limited, taken, _) = at_the_file_size_limit(&dir, program, 0, "echo line");
    let (short, prefix, room) = at_the_file_size_limit(&dir, program, 512, "printf '%02000d' 0");
    let mut part = nameless(&dir);
    let mut cut = Command::new(program);
    cut.arg("format-set")
        .stdout(File::open(program).unwrap())
        .stderr(part.try_clone().unwrap());
    let cut = run_limited(&mut cut, &dir, CUT);
    let mut kept = Vec::new();
    part.seek(SeekFrom::Start(0)).unwrap();
    part.read_to_end(&mut kept).unwrap();
    let output = run(None);
    let left: Vec<_> = (fs::read_dir(&dir).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(
        left.is_empty(),
        "{program:?} left {left:?} in its working directory {dir:?}"
    );
    fs::remove_dir(&dir).unwrap();
    for (refused, error, stream) in [
        (
            &unwritten,
            "Bad file descriptor (os error 9)",
            "a descriptor opened for reading alone",
        ),
        (
            &full,
            "No space left on device (os error 28)",
            "a device that takes no byte",
        ),
        (
            &broken,
            "Broken pipe (os error 32)",
            "a pipe whose reader has gone",
        ),
        (
            &limited,
            "File too large (os error 27)",
            "a file at the file size limit",
        ),
        (
            &short,
            "File too large (os error 27)",
            "a file whose size limit lies inside the set",
        ),
    ] {
        assert_eq!(
            String::from_utf8_lossy(&refused.stderr),
            format!("{name}: format-set: writing the answer: {error}\n"),
            "{program:?}, standard output on {stream}"
        );
        assert_eq!(
            refused.status.code(),
            Some(2),
            "{program:?}, standard output on {stream}: {refused:?}"
        );
    }
    assert_eq!(
        taken.len(),
        0,
        "{program:?}: the file at the limit took no byte"
    );
    assert_eq!(
        (
            closed.status.code(),
            String::from_utf8_lossy(&closed.stderr).as_ref()
        ),
        (Some(0), ""),
        "{program:?}, standard output closed at the start: the null device takes the set"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{program:?}: {stderr}");
    assert_eq!(stderr, "", "{program:?}");
    let set = String::from_utf8(output.stdout).unwrap();
    let digest = hashed(File::open(program).unwrap());
    let expected = format!(
        "format-set=1\nexecutable-sha256={digest}\n{}",
        declared_rows()
    );
    assert_eq!(set, expected, "{program:?}");
    let room = usize::try_from(room).unwrap();
    assert!(
        0 < room && room < expected.len(),
        "premise: the limit of {room} bytes lies inside the set's {} bytes",
        expected.len()
    );
    assert_eq!(
        String::from_utf8_lossy(&prefix),
        &expected[..room],
        "{program:?}: the file under the limit of {room} bytes holds the set's first bytes and no other"
    );
    let line =
        format!("{name}: format-set: writing the answer: Bad file descriptor (os error 9)\n");
    assert_eq!(
        (cut.status.code(), String::from_utf8_lossy(&kept).as_ref()),
        (Some(2), &line[..CUT as usize]),
        "{program:?}: a standard error whose limit lies inside the word's line keeps the line's first bytes"
    );
    let declared = kestrike::version::Declared::read(&set).unwrap_or_else(|refusal| {
        panic!("{program:?}: the set's reader refuses the set: {refusal}")
    });
    let read: String = (declared.digest.iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(read, digest, "{program:?}");
    assert_eq!(
        declared.set,
        kestrike::failover::rollout::FormatSet::current(),
        "{program:?}"
    );
    set
}

/// Holds `set`, a text a program's `format-set` printed, to the inspector's comparing word: `inspector`,
/// started as `format-compare` with two files of the text, one as the present set and one as the target,
/// exits 0 with the one line `compatible` and nothing on standard error. A third file holds the text with
/// its form line changed to another form, which the inspector's reader refuses: in the present set's place,
/// in the target's and in both, the one file given twice, the word exits 2 with no verdict and a line that
/// names the file. An inspector that called two operands of one path compatible without reading them
/// would print `compatible` for that last run. The inspector starts in a second directory of the helper's
/// own, which holds no entry behind each start ([`left_empty`]).
pub fn read_by_format_compare(inspector: &Path, set: &str) {
    let (dir, started) = (working_directory(), working_directory());
    let [present, target, damaged] = ["present", "target", "damaged"].map(|name| dir.join(name));
    let other = set.replacen("format-set=1\n", "format-set=2\n", 1);
    assert_ne!(other, set, "premise: the set opens with its form line");
    for (file, text) in [(&present, set), (&target, set), (&damaged, other.as_str())] {
        fs::write(file, text).unwrap();
    }
    let compared = |present: &Path, target: &Path| {
        let mut command = Command::new(inspector);
        command
            .env_clear()
            .current_dir(&started)
            .args([
                "format-compare".as_ref(),
                "--present".as_ref(),
                present.as_os_str(),
            ])
            .args(["--target".as_ref(), target.as_os_str()])
            .stdin(Stdio::null());
        let output = command.output().unwrap();
        left_empty(&started, &format!("{command:?}"));
        output
    };
    let output = compared(&present, &target);
    let refused = [
        (&damaged, &target),
        (&present, &damaged),
        (&damaged, &damaged),
    ]
    .map(|(present, target)| compared(present, target));
    for file in [&present, &target, &damaged] {
        fs::remove_file(file).unwrap();
    }
    fs::remove_dir(&dir).unwrap();
    fs::remove_dir(&started).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{set}: {stderr}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "compatible\n");
    assert_eq!(stderr, "");
    for (output, places) in refused.iter().zip(["present", "target", "both"]) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            (output.status.code(), output.stdout.as_slice()),
            (Some(2), &b""[..]),
            "a set of another form as {places}: {stderr}"
        );
        assert!(
            stderr.starts_with("kestrike-inspect: format-compare: ")
                && stderr.contains(&format!("{damaged:?}")),
            "a set of another form as {places}: {stderr}"
        );
    }
}

/// A program that cannot read its own file prints no set and ends 2 with the line
/// `<name>: format-set: reading /proc/self/exe failed: no set`: a copy of `program` that its
/// owner may execute and not read, where `name` is the program's name in that line. The copy is started under the name of `program`, the original, which the
/// case's user can read: a word that fell back to the file it was called by, where it could not read the
/// file the kernel started, would print the original's set and end 0. A child writes the copy: a descriptor
/// that this process held open for
/// writing could pass to a child of another case, and the kernel starts no file that is open for writing.
/// Where the case's user opens such a file all the same, as the superuser does, or the scratch directory
/// starts no program, the helper judges nothing, and it fails where `KESTRIKE_REQUIRE_BODY` is set, as a
/// case whose body cannot run does. The copy starts in a second directory of the helper's own, which holds
/// no entry behind the start ([`left_empty`]): a word that left a file where it could not read its
/// executable fails there.
pub fn an_unread_executable_prints_no_set(program: &Path, name: &str) {
    let (dir, started) = (working_directory(), working_directory());
    let copy = dir.join("copy");
    let copied = Command::new("/bin/cp")
        .current_dir(&started)
        .arg(program)
        .arg(&copy)
        .status();
    assert!(copied.unwrap().success(), "the copy of the program");
    left_empty(&started, "the copy's writer");
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o111)).unwrap();
    let ran = if File::open(&copy).is_ok() {
        Err("the case's user opens a file it may only execute")
    } else {
        let ran = Command::new(&copy)
            .arg0(program)
            .env_clear()
            .current_dir(&started)
            .arg("format-set")
            .stdin(Stdio::null())
            .output();
        left_empty(&started, "the copy that may not read its own file");
        match ran {
            Err(error) if error.kind() == ErrorKind::PermissionDenied => {
                Err("the copy's directory starts no program")
            }
            ran => Ok(ran.unwrap()),
        }
    };
    fs::remove_file(&copy).unwrap();
    fs::remove_dir(&dir).unwrap();
    fs::remove_dir(&started).unwrap();
    let output = match ran {
        Ok(output) => output,
        Err(reason) => return not_run(reason),
    };
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "", "{name}");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        format!("{name}: format-set: reading /proc/self/exe failed: no set\n")
    );
}

/// A copy of `program`, opened, its name unlinked and its directory removed, is started from the held
/// descriptor with the word `format-set`: it ends 0 with nothing on standard error, and the digest it prints
/// is the `sha256sum` digest of the bytes the held descriptor gives. After the unlink
/// `std::env::current_exe()` reports a path that names no file, while `/proc/self/exe` still refers to the
/// running executable, so a word that resolved the kernel's link to a path and opened that path again
/// prints no set here. Where the start is refused with `PermissionDenied` or `NotFound` the helper calls
/// [`not_run`]. The copy starts in a second directory of the helper's own, which holds no entry behind the
/// start ([`left_empty`]).
#[allow(
    dead_code,
    reason = "one target holds the read through the kernel's link, for the one function every program's word calls"
)]
pub fn an_unlinked_executable_prints_its_own_digest(program: &Path) {
    let (dir, started) = (working_directory(), working_directory());
    let copy = dir.join("copy");
    let copied = Command::new("/bin/cp")
        .current_dir(&started)
        .arg(program)
        .arg(&copy)
        .status();
    assert!(copied.unwrap().success(), "the copy of the program");
    left_empty(&started, "the copy's writer");
    let held = File::open(&copy).unwrap();
    fs::remove_file(&copy).unwrap();
    fs::remove_dir(&dir).unwrap();
    // `/proc/self/fd` gives `Command` an executable path backed by the open descriptor after unlinking.
    let ran = Command::new(format!("/proc/self/fd/{}", held.as_raw_fd()))
        .arg0(CALLED)
        .env_clear()
        .current_dir(&started)
        .arg("format-set")
        .stdin(Stdio::null())
        .output();
    left_empty(&started, "the copy whose name is unlinked");
    fs::remove_dir(&started).unwrap();
    let output = match ran {
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {
            return not_run("the copy's directory starts no program");
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return not_run("/proc names no descriptor of the starting process");
        }
        ran => ran.unwrap(),
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{program:?}: {stderr}");
    assert_eq!(stderr, "", "{program:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!(
            "format-set=1\nexecutable-sha256={}\n{}",
            hashed(held),
            declared_rows()
        ),
        "{program:?}"
    );
}
