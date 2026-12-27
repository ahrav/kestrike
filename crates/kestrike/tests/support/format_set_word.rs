//! What a program's word `format-set` owes, for the case of each program beside the inspector that has the
//! word. A test target includes this file by path and gives [`printed_set`] the program it built.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// The name [`printed_set`] starts its program under: the path of the shell, a file of the host that is no
/// program of this workspace, which [`at_the_file_size_limit`] starts as well.
const CALLED: &str = "/bin/sh";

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

/// The SHA-256 of the file at `path` as the host's `sha256sum` gives it for its standard input: 64 lowercase
/// hexadecimal digits. The program is no code of this workspace, so the digest a program prints is held to
/// another implementation than the one that made it.
fn hashed(path: &Path) -> String {
    let output = Command::new("sha256sum")
        .stdin(File::open(path).unwrap())
        .output()
        .unwrap_or_else(|error| panic!("premise: sha256sum starts: {error}"));
    assert!(output.status.success(), "premise: {output:?}");
    let line = String::from_utf8(output.stdout).unwrap();
    line.split(' ').next().unwrap().to_owned()
}

/// A new, empty directory of the helper's own, closed to other users, under the directory for temporary files,
/// by a name `mkdtemp` chooses, so no reading of a clock and no count names it.
fn working_directory() -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let template = std::env::temp_dir().join("format-set-word-XXXXXX");
    let mut template = template.into_os_string().into_vec();
    template.push(0);
    // SAFETY: `template` is this function's own buffer and ends with a NUL byte; `mkdtemp` writes the chosen
    // name over its last six letters and keeps its length.
    let made = unsafe { libc::mkdtemp(template.as_mut_ptr().cast()) };
    assert!(
        !made.is_null(),
        "premise: a new directory under the directory for temporary files: {}",
        std::io::Error::last_os_error()
    );
    template.pop();
    std::ffi::OsString::from_vec(template).into()
}

/// Starts `program` with the word on a standard output that is a regular file under a file size limit of
/// `blocks` blocks, and returns the run, the bytes its file holds behind it, and the limit in bytes. A shell
/// sets that limit, `ulimit -f` with `blocks`, and becomes the program. Each file has no name, in the
/// directory for temporary files, so the run leaves no entry. The premise runs `write`, a shell command that
/// writes more than the limit takes, under the same limit to a file of its own, and shows that the write ends
/// a process that keeps the limit's signal at its default disposition, as the shell itself does: a case whose
/// own process ignored the signal would hand that to its children, and a word that never took the signal as
/// an error would pass there. The bytes the premise's file holds are the limit: none under a limit of zero,
/// and one block of the shell's under a limit of one.
fn at_the_file_size_limit(program: &Path, blocks: u32, write: &str) -> (Output, Vec<u8>, u64) {
    let nameless = || {
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_TMPFILE)
            .open(std::env::temp_dir())
            .unwrap()
    };
    let limited = |file: &File, script: &str, words: &[&OsStr]| -> Output {
        Command::new("/bin/sh")
            .env_clear()
            .args(["-c", script, "sh"])
            .args(words)
            .stdin(Stdio::null())
            .stdout(file.try_clone().unwrap())
            .output()
            .unwrap()
    };
    let (probe, mut file) = (nameless(), nameless());
    let premise = limited(&probe, &format!("ulimit -f {blocks}; {write}"), &[]);
    assert_eq!(
        premise.status.signal(),
        Some(libc::SIGXFSZ),
        "premise: a write at the limit ends a process by the limit's signal: {premise:?}"
    );
    let output = limited(
        &file,
        &format!("ulimit -f {blocks}; exec \"$@\""),
        &[program.as_os_str(), "format-set".as_ref()],
    );
    let mut held = Vec::new();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.read_to_end(&mut held).unwrap();
    (output, held, probe.metadata().unwrap().len())
}

/// Starts `program` with the one word `format-set`, an empty environment and no standard input, and holds the
/// run to the word's contract: exit status 0, nothing on standard error, and on standard output the form
/// line, the digest line with the SHA-256 of `program`'s own file, as [`hashed`] gives it, and the rows of
/// the set this build declares, with nothing behind them. A program that printed another file's digest, in
/// the same 64 digits, fails the comparison. The run is started under the name [`CALLED`], the path of
/// another program of the host, in the place of `program`'s own path: a word that read the digest of the
/// file it was called by, and not of the file the kernel started, prints that program's digest and fails the
/// comparison as well. The reader of one set takes the text back as that digest and
/// that set. Four further runs, on a standard output that takes no set whole, are each held to exit status 2
/// and the line `<name>: format-set: writing the answer: ` with the kernel's error: a descriptor opened for
/// reading alone, where a program that printed through the process's own handle, which reports such a write
/// as done, would end 0; a device that takes no byte; a regular file at the process's file size limit,
/// where a word that kept the limit's signal at its default disposition would end by the signal, with no
/// status; and a regular file whose size limit, one block, lies inside the set, which then holds the set's
/// first bytes up to the limit and nothing else: a word that took the count of one `write` for the whole set
/// would end 0 there, behind a set that is cut short. The runs with a working directory start in
/// [`working_directory`], which holds no entry behind them: a word that made a file beside its set fails
/// there. Returns the set's text.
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
        command.output().unwrap()
    };
    let unwritten = run(Some(File::open(program).unwrap()));
    let full = fs::OpenOptions::new().write(true).open("/dev/full");
    let full = run(Some(full.unwrap()));
    let (limited, taken, _) = at_the_file_size_limit(program, 0, "echo line");
    let (short, prefix, room) = at_the_file_size_limit(program, 1, "printf '%02000d' 0");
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
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{program:?}: {stderr}");
    assert_eq!(stderr, "", "{program:?}");
    let set = String::from_utf8(output.stdout).unwrap();
    let digest = hashed(program);
    let expected = format!(
        "format-set=1\nexecutable-sha256={digest}\n{}",
        declared_rows()
    );
    assert_eq!(set, expected, "{program:?}");
    let room = usize::try_from(room).unwrap();
    assert!(
        0 < room && room < expected.len(),
        "premise: the limit of one block, {room} bytes, lies inside the set's {} bytes",
        expected.len()
    );
    assert_eq!(
        String::from_utf8_lossy(&prefix),
        &expected[..room],
        "{program:?}: the file under the limit of {room} bytes holds the set's first bytes and no other"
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
/// started as `format-compare` with a file of the text as the present set and as the target, exits 0 with
/// the one line `compatible` and nothing on standard error. A set of another form than the inspector's own
/// ends 2 there.
pub fn read_by_format_compare(inspector: &Path, set: &str) {
    let dir = working_directory();
    let file = dir.join("set");
    fs::write(&file, set).unwrap();
    let output = Command::new(inspector)
        .env_clear()
        .args([
            "format-compare".as_ref(),
            "--present".as_ref(),
            file.as_os_str(),
        ])
        .args(["--target".as_ref(), file.as_os_str()])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    fs::remove_file(&file).unwrap();
    fs::remove_dir(&dir).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{set}: {stderr}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "compatible\n");
    assert_eq!(stderr, "");
}

/// A program that cannot read its own file prints no set and ends 2 with the line
/// `<name>: format-set: reading /proc/self/exe failed: no set`: a copy of `program`, named `name`, that its
/// owner may execute and not read. The copy is started under the name of `program`, the original, which the
/// case's user can read: a word that fell back to the file it was called by, where it could not read the
/// file the kernel started, would print the original's set and end 0. A child writes the copy: a descriptor
/// that this process held open for
/// writing could pass to a child of another case, and the kernel starts no file that is open for writing.
/// Where the case's user opens such a file all the same, as the superuser does, or the scratch directory
/// starts no program, the helper judges nothing, and it fails where `KESTRIKE_REQUIRE_BODY` is set, as a
/// case whose body cannot run does.
pub fn an_unread_executable_prints_no_set(program: &Path, name: &str) {
    let dir = working_directory();
    let copy = dir.join(name);
    let copied = Command::new("/bin/cp").arg(program).arg(&copy).status();
    assert!(copied.unwrap().success(), "the copy of the program");
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o111)).unwrap();
    let ran = if File::open(&copy).is_ok() {
        Err("the case's user opens a file it may only execute")
    } else {
        let started = Command::new(&copy)
            .arg0(program)
            .env_clear()
            .arg("format-set")
            .stdin(Stdio::null())
            .output();
        match started {
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                Err("the copy's directory starts no program")
            }
            ran => Ok(ran.unwrap()),
        }
    };
    fs::remove_dir_all(&dir).unwrap();
    let output = match ran {
        Ok(output) => output,
        Err(reason) => {
            assert!(
                std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
                "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
            );
            eprintln!("not run: {reason}");
            return;
        }
    };
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "", "{name}");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        format!("{name}: format-set: reading /proc/self/exe failed: no set\n")
    );
}
