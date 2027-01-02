use std::collections::BTreeSet;
use std::ffi::{CStr, c_char, c_int, c_uint, c_ulong};
use std::io::{ErrorKind, PipeWriter, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::string::String;
use std::time::{Duration, Instant};
use std::vec::Vec;
use std::{format, fs, vec};

use crate::generated_tests::install_answers;
use crate::generators_tests::{judged_output, scratch};

unsafe extern "C" {
    fn spdk_sys_cpu_refusal(
        hwcap: c_ulong,
        program: *const c_char,
        line: *mut c_char,
        capacity: usize,
    ) -> usize;
    fn spdk_sys_cpu_gate(hwcap: c_ulong, program: *const c_char);
    fn signal(signal: c_int, handler: usize) -> usize;
    fn setrlimit(resource: c_int, limit: *const [u64; 2]) -> c_int;
    fn memfd_create(name: *const c_char, flags: c_uint) -> c_int;
    fn fcntl(descriptor: c_int, command: c_int, ...) -> c_int;
    fn ioctl(descriptor: c_int, request: c_ulong, ...) -> c_int;
    fn setsid() -> c_int;
}

/// These constants match the AArch64 Linux ABI.
const SIGHUP: c_int = 1;
const SIGPIPE: c_int = 13;
const SIGTTOU: c_int = 22;
const SIG_DFL: usize = 0;
const SIG_IGN: usize = 1;
const RLIMIT_FSIZE: c_int = 1;
const F_GETFL: c_int = 3;
const F_SETFL: c_int = 4;
const O_NONBLOCK: c_int = 0o4000;
const O_NOCTTY: c_int = 0o400;
const TIOCGPTN: c_ulong = 0x8004_5430;
const TIOCSPTLCK: c_ulong = 0x4004_5431;
const TIOCGPGRP: c_ulong = 0x540f;
const TCGETS: c_ulong = 0x5401;
const TCSETS: c_ulong = 0x5402;
const TOSTOP: c_uint = 0o400;

/// `FEATURES` pairs `/proc/cpuinfo` names with their `AT_HWCAP` bits from the kernel's
/// `asm/hwcap.h`, in bit order.
const FEATURES: [(&str, c_ulong); 9] = [
    ("asimd", 1 << 1),
    ("aes", 1 << 3),
    ("pmull", 1 << 4),
    ("sha1", 1 << 5),
    ("sha2", 1 << 6),
    ("crc32", 1 << 7),
    ("atomics", 1 << 8),
    ("sve", 1 << 22),
    ("ilrcpc", 1 << 26),
];

/// `LISTED` maps the Arm flags that `install()` recognizes in `RTE_COMPILE_TIME_CPUFLAGS` to
/// their `/proc/cpuinfo` names.
const LISTED: [(&str, &str); 7] = [
    ("RTE_CPUFLAG_NEON", "asimd"),
    ("RTE_CPUFLAG_AES", "aes"),
    ("RTE_CPUFLAG_PMULL", "pmull"),
    ("RTE_CPUFLAG_SHA1", "sha1"),
    ("RTE_CPUFLAG_SHA2", "sha2"),
    ("RTE_CPUFLAG_CRC32", "crc32"),
    ("RTE_CPUFLAG_SVE", "sve"),
];

/// `CORES` supplies the feature requirements implied by `-mcpu`.
const CORES: [(&str, &[&str]); 3] = [
    ("neoverse-n1", &["atomics"]),
    ("neoverse-v1", &["atomics", "ilrcpc"]),
    ("neoverse-v2", &["atomics", "ilrcpc"]),
];

const PROGRAM: &CStr = c"kestrike-case";

/// `required` returns each matching [`FEATURES`] entry once, in table order.
fn required(core: &str, listed: &str) -> Vec<(&'static str, c_ulong)> {
    let atomic = CORES.iter().find(|(name, _)| *name == core);
    let mut names = atomic
        .unwrap_or_else(|| panic!("no rule for the core {core}"))
        .1
        .to_vec();
    for word in listed.split(',') {
        let named = LISTED.iter().find(|(flag, _)| *flag == word.trim());
        names.push(
            named
                .unwrap_or_else(|| panic!("{word} is no listed name"))
                .1,
        );
    }
    let required = FEATURES
        .into_iter()
        .filter(|(name, _)| names.contains(name));
    required.collect()
}

fn install() -> (String, Vec<(&'static str, c_ulong)>) {
    let answers = install_answers();
    let core = answers
        .cflags
        .iter()
        .find_map(|flag| flag.strip_prefix("-mcpu="))
        .unwrap_or_else(|| panic!("the install's flags name no core: {:?}", answers.cflags));
    let header = Path::new(&answers.includedir).join("rte_build_config.h");
    let text = fs::read_to_string(&header).unwrap();
    let listed = text
        .lines()
        .find_map(|line| line.strip_prefix("#define RTE_COMPILE_TIME_CPUFLAGS "))
        .unwrap_or_else(|| panic!("{} lists no features", header.display()));
    (String::from(core), required(core, listed))
}

fn refusal_of(program: &str, lacking: &[&str], core: &str) -> String {
    format!(
        "{program}: refused: this host's CPU lacks {}, which the native install in this process \
         is compiled for ({core}); start it on a host whose CPU has them, or start a build made \
         for this host's CPU\n",
        lacking.join(", ")
    )
}

/// `refusal` returns the length reported by `spdk_sys_cpu_refusal` and the first
/// `min(length, capacity)` buffer bytes as a UTF-8 string.
fn refusal(hwcap: c_ulong, capacity: usize) -> (usize, String) {
    let mut line = vec![0_u8; capacity];
    // SAFETY: the program name is a NUL-terminated string, and `line` holds `capacity` writable bytes.
    let length = unsafe {
        spdk_sys_cpu_refusal(hwcap, PROGRAM.as_ptr(), line.as_mut_ptr().cast(), capacity)
    };
    line.truncate(length.min(capacity));
    (length, String::from_utf8(line).unwrap())
}

/// `whole` returns the `AT_HWCAP` mask with exactly the bits in `required` set.
fn whole(required: &[(&str, c_ulong)]) -> c_ulong {
    required.iter().fold(0, |word, (_, bit)| word | bit)
}

#[test]
fn a_cpu_with_each_required_feature_gets_no_line() {
    let (_, required) = install();
    assert_eq!(refusal(whole(&required), 512), (0, String::new()));
    assert_eq!(refusal(c_ulong::MAX, 512), (0, String::new()));
}

#[test]
fn a_cpu_that_lacks_one_feature_is_refused_by_that_name_where_the_install_requires_it() {
    let (core, required) = install();
    for (name, bit) in FEATURES {
        let (length, line) = refusal(!bit, 512);
        if required.iter().any(|(needed, _)| *needed == name) {
            assert_eq!(line, refusal_of("kestrike-case", &[name], &core));
            assert_eq!(length, line.len(), "{name}");
        } else {
            assert_eq!((length, line), (0, String::new()), "{name}");
        }
    }
}

#[test]
fn a_cpu_with_no_feature_is_refused_with_each_required_name_in_bit_order() {
    let (core, required) = install();
    let names: Vec<&str> = required.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        refusal(0, 512).1,
        refusal_of("kestrike-case", &names, &core)
    );
}

#[test]
fn a_refusal_longer_than_its_buffer_is_cut_and_reports_its_whole_length() {
    let (length, line) = refusal(0, 512);
    assert_eq!(length, line.len(), "512 bytes hold the whole refusal");
    assert_eq!(refusal(0, 20), (length, String::from(&line[..20])));
    assert_eq!(refusal(0, 0), (length, String::new()));
}

/// [`WORD`] names the environment variable that selects [`CHILD`]'s gate input.
const WORD: &str = "SPDK_SYS_CPU_GATE_WORD";
const CHILD: &str = "cpu_tests::a_gate_child_gives_the_gate_the_stated_word";

#[test]
fn a_gate_child_gives_the_gate_the_stated_word() {
    let Some(stated) = std::env::var_os(WORD) else {
        return;
    };
    let (_, required) = install();
    let refused = whole(&required) & !atomics();
    let word = match stated.to_str() {
        Some("zero") => 0,
        Some("whole") => whole(&required),
        Some("refused") => refused,
        Some("closed-pipe") => {
            // SAFETY: `SIG_DFL` is a valid disposition for `SIGPIPE`.
            unsafe { signal(SIGPIPE, SIG_DFL) };
            refused
        }
        Some("file-limit") => {
            // SAFETY: the limit is a readable pair of the soft and the hard limit.
            assert_eq!(unsafe { setrlimit(RLIMIT_FSIZE, &[0, 0]) }, 0);
            refused
        }
        Some("background") => {
            // SAFETY: `SIG_DFL` is a valid disposition for `SIGTTOU`.
            unsafe { signal(SIGTTOU, SIG_DFL) };
            assert!(!blocked(SIGTTOU), "premise: SIGTTOU reaches this thread");
            refused
        }
        Some("terminal") => return a_background_gate_writes_to_a_terminal_that_stops_writers(),
        other => panic!("{other:?} states no word"),
    };
    // SAFETY: the program name is a NUL-terminated string.
    unsafe { spdk_sys_cpu_gate(word, PROGRAM.as_ptr()) };
}

fn atomics() -> c_ulong {
    let named = FEATURES.iter().find(|(name, _)| *name == "atomics");
    named.unwrap().1
}

fn blocked(signal: c_int) -> bool {
    let status = fs::read_to_string("/proc/thread-self/status").unwrap();
    let mask = status.lines().find_map(|line| line.strip_prefix("SigBlk:"));
    let mask = u64::from_str_radix(mask.unwrap().trim(), 16).unwrap();
    mask & (1 << (signal - 1)) != 0
}

fn gate_command(word: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", CHILD, "--test-threads=1", "--nocapture"])
        .env(WORD, word);
    command
}

/// `gate_child` runs [`CHILD`] with [`WORD`] set to `word` and returns the exit code, whether
/// standard output holds `1 passed`, and standard error.
fn gate_child(word: &str) -> (Option<i32>, bool, String) {
    let output = gate_command(word).output().unwrap();
    let passed = String::from_utf8_lossy(&output.stdout).contains("1 passed");
    let stderr = String::from_utf8(output.stderr).unwrap();
    (output.status.code(), passed, stderr)
}

#[test]
fn the_gate_ends_a_process_whose_cpu_lacks_atomics_with_the_line_alone_at_status_126() {
    let (core, _) = install();
    let line = refusal_of("kestrike-case", &["atomics"], &core);
    assert_eq!(gate_child("refused"), (Some(126), false, line));
}

#[test]
fn the_gate_returns_for_a_cpu_with_each_required_feature_and_for_a_zero_word() {
    for word in ["whole", "zero"] {
        assert_eq!(gate_child(word), (Some(0), true, String::new()), "{word}");
    }
}

/// The gate exits with status 126 when its diagnostic write encounters a pipe with no readers or
/// a zero file size limit.
#[test]
fn the_gate_exits_126_where_the_stream_refuses_its_line() {
    let refused = |word: &str, stderr: Stdio| {
        let child = gate_command(word).stderr(stderr).output().unwrap();
        child.status.code()
    };
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    assert_eq!(refused("closed-pipe", writer.into()), Some(126));
    // SAFETY: the name is a NUL-terminated string.
    let memory = unsafe { memfd_create(c"cpu-case".as_ptr(), 0) };
    assert!(memory >= 0, "memfd_create");
    // SAFETY: `memory` is an open descriptor that this case alone owns.
    let file = unsafe { fs::File::from_raw_fd(memory) };
    let stream = file.try_clone().unwrap();
    assert_eq!(refused("file-limit", stream.into()), Some(126));
    assert_eq!(
        file.metadata().unwrap().len(),
        0,
        "the limit refused the line"
    );
}

const LIMIT: Duration = Duration::from_secs(60);

/// If `ended` observes a stopped child or reaches [`LIMIT`] while the child is still running, it
/// attempts to kill and reap the child.
fn ended(child: &mut Child) -> Result<ExitStatus, &'static str> {
    let began = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return Ok(status);
        }
        let stat = fs::read_to_string(format!("/proc/{}/stat", child.id())).unwrap_or_default();
        let stopped = stat
            .rsplit_once(") ")
            .is_some_and(|(_, state)| state.starts_with('T'));
        if stopped || began.elapsed() >= LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if stopped {
                "a signal stopped the child"
            } else {
                "the child ran past the limit"
            });
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `fill` sets `O_NONBLOCK`, writes zeros to `pipe` until a one-byte write returns `WouldBlock`,
/// restores the descriptor's flags and returns the count of bytes written.
fn fill(pipe: &PipeWriter) -> usize {
    let descriptor = pipe.as_raw_fd();
    // SAFETY: `pipe` keeps `descriptor` open; `F_GETFL` requires only the descriptor and command.
    let flags = unsafe { fcntl(descriptor, F_GETFL) };
    assert!(flags >= 0, "F_GETFL");
    // SAFETY: `pipe` keeps `descriptor` open; `F_SETFL` takes the flags as an `int`.
    let set = unsafe { fcntl(descriptor, F_SETFL, flags | O_NONBLOCK) };
    assert_eq!(set, 0, "F_SETFL");
    let mut filled = 0;
    for chunk in [&[0_u8; 4096][..], &[0_u8; 1][..]] {
        loop {
            let mut pipe = pipe;
            match pipe.write(chunk) {
                Ok(taken) => filled += taken,
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) => panic!("the fill: {error}"),
            }
        }
    }
    // SAFETY: `pipe` keeps `descriptor` open; `F_SETFL` takes the flags as an `int`.
    let restored = unsafe { fcntl(descriptor, F_SETFL, flags) };
    assert_eq!(restored, 0, "F_SETFL");
    filled
}

/// A blocking write to a full pipe waits for the pipe's reader. With the reader open and idle,
/// the gate exits with status 126 and the pipe holds the fill's bytes alone.
#[test]
fn the_gate_exits_126_where_a_full_pipe_with_a_reader_takes_no_byte() {
    let (mut reader, writer) = std::io::pipe().unwrap();
    let filled = fill(&writer);
    let mut child = gate_command("refused")
        .stdout(Stdio::null())
        .stderr(writer)
        .spawn()
        .unwrap();
    assert_eq!(ended(&mut child).map(|status| status.code()), Ok(Some(126)));
    let mut held = Vec::new();
    reader.read_to_end(&mut held).unwrap();
    assert_eq!(held, vec![0_u8; filled]);
}

/// The supervisor creates a session, acquires the pseudoterminal as its controlling terminal, and
/// sets `TOSTOP`. It starts the gate in a background process group with that terminal as
/// standard error.
fn a_background_gate_writes_to_a_terminal_that_stops_writers() {
    // SAFETY: `setsid` reads and writes no memory of the caller.
    assert!(unsafe { setsid() } != -1, "premise: a session of its own");
    // The kernel sends `SIGHUP` to the session leader when the terminal's master closes.
    // SAFETY: `SIG_IGN` is a valid disposition for `SIGHUP`.
    unsafe { signal(SIGHUP, SIG_IGN) };
    let mut master = fs::File::options()
        .read(true)
        .write(true)
        .custom_flags(O_NOCTTY | O_NONBLOCK)
        .open("/dev/ptmx")
        .unwrap();
    let (unlocked, mut number): (c_int, c_uint) = (0, 0);
    // SAFETY: `master` is open; `TIOCSPTLCK` reads the `int` at `unlocked` and `TIOCGPTN` writes
    // the `unsigned int` at `number`.
    let named = unsafe {
        ioctl(master.as_raw_fd(), TIOCSPTLCK, &raw const unlocked) == 0
            && ioctl(master.as_raw_fd(), TIOCGPTN, &raw mut number) == 0
    };
    assert!(named, "premise: an unlocked pseudoterminal");
    let terminal = fs::File::options()
        .read(true)
        .write(true)
        .open(format!("/dev/pts/{number}"))
        .unwrap();
    let (mut modes, mut foreground): ([c_uint; 9], c_int) = ([0; 9], 0);
    // SAFETY: `terminal` is open; `modes` spans the kernel's 36-byte `termios`, which `TCGETS`
    // writes and `TCSETS` reads and whose `c_lflag` is `modes[3]`; `TIOCGPGRP` writes the `pid_t`
    // at `foreground`.
    let stops = unsafe {
        ioctl(terminal.as_raw_fd(), TCGETS, &raw mut modes) == 0
            && {
                modes[3] |= TOSTOP;
                ioctl(terminal.as_raw_fd(), TCSETS, &raw const modes) == 0
            }
            && ioctl(terminal.as_raw_fd(), TIOCGPGRP, &raw mut foreground) == 0
    };
    assert!(
        stops && foreground.cast_unsigned() == std::process::id(),
        "premise: the pseudoterminal is the session's controlling terminal and stops background \
         writers"
    );
    let mut writer = gate_command("background")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(terminal.try_clone().unwrap())
        .spawn()
        .unwrap();
    assert_eq!(
        ended(&mut writer).map(|status| status.code()),
        Ok(Some(126))
    );
    let (core, _) = install();
    let (began, mut shown) = (Instant::now(), Vec::new());
    while !shown.ends_with(b"\n") && began.elapsed() < LIMIT {
        let mut part = [0; 4096];
        match master.read(&mut part) {
            Ok(taken) => shown.extend_from_slice(&part[..taken]),
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    let shown = String::from_utf8(shown).unwrap().replace("\r\n", "\n");
    assert_eq!(shown, refusal_of("kestrike-case", &["atomics"], &core));
}

/// With `TOSTOP` set, a write to the controlling terminal can trigger `SIGTTOU` for the writer's
/// entire background process group, and the signal's default action stops the group's processes.
#[test]
fn the_gate_writes_its_line_to_a_terminal_that_stops_background_writers_and_exits_126() {
    let (code, passed, stderr) = gate_child("terminal");
    assert_eq!((code, passed), (Some(0), true), "{stderr}");
}

fn preload(dir: &Path, name: &str, hidden: &str) -> PathBuf {
    let object = dir.join(name);
    let compiled = Command::new("cc")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-shared"])
        .args(["-fPIC", &format!("-DHIDDEN={hidden}")])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cpu_tests/hwcap.c"))
        .arg("-o")
        .args([object.as_os_str(), "-ldl".as_ref()])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&compiled.stderr);
    assert!(compiled.status.success(), "{hidden}: {stderr}");
    object
}

fn started(
    program: &Path,
    arguments: &[&str],
    preload: Option<&Path>,
) -> (Option<i32>, String, String) {
    let mut command = Command::new(program);
    command.args(arguments).stdin(Stdio::null());
    if let Some(preload) = preload {
        command.env("LD_PRELOAD", preload);
    }
    let output = command.output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    (output.status.code(), stdout, stderr)
}

/// The `--list` control verifies that the harness can list this test with `LD_PRELOAD` set.
#[test]
fn a_start_of_this_executable_on_a_cpu_without_atomics_ends_at_126_ahead_of_the_harness() {
    let (core, _) = install();
    let dir = scratch("cpu-entry");
    let exe = std::env::current_exe().unwrap();
    let whole = preload(&dir, "whole.so", "0");
    let (code, listed, stderr) = started(&exe, &["--list"], Some(&whole));
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert!(listed.contains("ends_at_126_ahead_of_the_harness: test\n"));
    let hidden = preload(&dir, "hidden.so", "HWCAP_ATOMICS");
    let line = refusal_of(
        exe.file_name().unwrap().to_str().unwrap(),
        &["atomics"],
        &core,
    );
    let refused = (Some(126), String::new(), line);
    assert_eq!(started(&exe, &["--list"], Some(&hidden)), refused);
    fs::remove_dir_all(&dir).unwrap();
}

/// `-mcpu=generic` keeps the compiler's CPU selection separate from the `RTE_MACHINE` value under
/// test.
fn stand_in(dir: &Path, core: &str, flags: &[&str]) -> Result<PathBuf, String> {
    let (header, main, program) = (dir.join("header.h"), dir.join("main.c"), dir.join(core));
    let listed = "RTE_CPUFLAG_NEON,RTE_CPUFLAG_CRC32";
    let defined =
        format!("#define RTE_MACHINE \"{core}\"\n#define RTE_COMPILE_TIME_CPUFLAGS {listed}\n");
    fs::write(&header, defined).unwrap();
    fs::write(&main, "int main(void) { return 0; }\n").unwrap();
    let compiled = Command::new("cc")
        .args(["-Wall", "-Wextra", "-Werror", "-include"])
        .arg(&header)
        .args(flags)
        .arg("-mcpu=generic")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("native/cpu.c"))
        .args([main.as_os_str(), "-o".as_ref(), program.as_os_str()])
        .output()
        .unwrap();
    if compiled.status.success() {
        Ok(program)
    } else {
        Err(String::from_utf8_lossy(&compiled.stderr).into_owned())
    }
}

/// For `neoverse-n1`, the expected refusal lists `atomics` in addition to the features from
/// `RTE_COMPILE_TIME_CPUFLAGS`.
#[test]
fn a_neoverse_n1_install_requires_its_list_and_atomics_and_an_unruled_core_fails_the_compile() {
    let dir = scratch("cpu-cores");
    let n1 = stand_in(&dir, "neoverse-n1", &["-mcpu=neoverse-n1"]).unwrap();
    let runs = (Some(0), String::new(), String::new());
    assert_eq!(started(&n1, &[], None), runs, "premise: this host's CPU");
    let graviton2 = preload(&dir, "graviton2.so", "(HWCAP_SVE | HWCAP_ILRCPC)");
    assert_eq!(started(&n1, &[], Some(&graviton2)), runs);
    let hidden = "(HWCAP_ASIMD | HWCAP_CRC32 | HWCAP_ATOMICS)";
    let bare = preload(&dir, "bare.so", hidden);
    let line = refusal_of("neoverse-n1", &["asimd", "crc32", "atomics"], "neoverse-n1");
    let refused = (Some(126), String::new(), line);
    assert_eq!(started(&n1, &[], Some(&bare)), refused);
    for (core, flags) in [
        ("armv8a", &["-march=armv8-a+crc"][..]),
        ("neoverse-n2", &[]),
    ] {
        let refused = stand_in(&dir, core, flags).unwrap_err();
        let rule = "RTE_MACHINE names a core with no rule here";
        assert!(refused.contains(rule), "{core}: {refused}");
    }
    fs::remove_dir_all(&dir).unwrap();
}

const SANITIZER_CONSTRUCTOR: &str = ".init_array.00099";

#[derive(Default)]
struct Member<'a> {
    sections: Vec<&'a str>,
    /// Each function's section, offset there, size and name.
    functions: Vec<(&'a str, u64, u64, &'a str)>,
    /// Each relocation's section, offset there, symbol and addend.
    relocations: Vec<(&'a str, u64, &'a str, u64)>,
}

impl<'a> Member<'a> {
    fn all(listed: &'a str) -> Vec<Self> {
        let hex = |word: &str| u64::from_str_radix(word, 16).ok();
        let mut members = vec![Self::default()];
        let mut relocated = "";
        for line in listed.lines() {
            if line.starts_with("File: ") {
                members.push(Self::default());
            }
            let member = members.last_mut().unwrap();
            if let Some(named) = line.strip_prefix("Relocation section '.rela") {
                relocated = named.split('\'').next().unwrap();
            }
            let words: Vec<&str> = line.split_whitespace().collect();
            let section = line
                .strip_prefix("  [")
                .and_then(|line| line.split_once("] "));
            if let Some((index, named)) = section
                && index != "Nr"
            {
                assert_eq!(index.trim().parse(), Ok(member.sections.len()), "{line}");
                member
                    .sections
                    .push(named.split_whitespace().next().unwrap_or(""));
            } else if let [_, start, size, "FUNC", _, _, index, name] = words[..]
                && let Ok(index) = index.parse::<usize>()
            {
                let size = match size.strip_prefix("0x") {
                    Some(size) => hex(size).unwrap(),
                    None => size.parse().unwrap(),
                };
                let start = hex(start).unwrap();
                member
                    .functions
                    .push((member.sections[index], start, size, name));
            } else if let [offset, _, kind, _, symbol, "+", addend] = words[..]
                && kind.starts_with("R_")
            {
                let (offset, addend) = (hex(offset).unwrap(), hex(addend).unwrap());
                member.relocations.push((relocated, offset, symbol, addend));
            }
        }
        members
    }

    fn sanitizer_s(&self, symbol: &str, addend: u64) -> bool {
        self.functions.iter().any(|(section, start, size, name)| {
            let led = *name == symbol && addend == 0 || *section == symbol && *start == addend;
            let within = *start..*start + *size;
            let (own, other): (BTreeSet<_>, BTreeSet<_>) = self
                .relocations
                .iter()
                .filter(|(holder, offset, ..)| holder == section && within.contains(offset))
                .map(|(_, _, reached, addend)| (*reached, *addend))
                .partition(|(reached, _)| reached.starts_with("__asan_"));
            let table = usize::from(own.contains(&("__asan_register_globals", 0)));
            led && own.contains(&("__asan_init", 0)) && other.len() <= table
        })
    }

    fn constructors(&self, sanitized: bool) -> Vec<String> {
        let kinds = [".init_array", ".preinit_array", ".ctors"];
        let named = self.sections.iter().copied();
        let mut found: Vec<&str> = named
            .filter(|name| kinds.iter().any(|kind| name.starts_with(kind)))
            .collect();
        let entries = self
            .relocations
            .iter()
            .filter(|entry| entry.0 == SANITIZER_CONSTRUCTOR);
        let led: Vec<bool> = entries
            .map(|entry| self.sanitizer_s(entry.2, entry.3))
            .collect();
        if sanitized && !led.is_empty() && led.iter().all(|led| *led) {
            found.retain(|name| *name != SANITIZER_CONSTRUCTOR);
        }
        found.into_iter().map(String::from).collect()
    }
}

fn constructor_sections(file: &Path, sanitized: bool) -> Vec<String> {
    let listed = Command::new("readelf")
        .args(["-S", "-r", "-s", "-W"])
        .arg(file)
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&listed.stderr);
    assert!(listed.status.success(), "{}: {stderr}", file.display());
    let listed = String::from_utf8(listed.stdout).unwrap();
    let members = Member::all(&listed);
    members
        .iter()
        .flat_map(|member| member.constructors(sanitized))
        .collect()
}

fn own_constructor_sections(file: &Path) -> Vec<String> {
    constructor_sections(file, cfg!(spdk_sys_asan))
}

#[test]
fn a_priority_99_entry_is_left_out_only_where_it_starts_the_sanitizer() {
    let dir = scratch("cpu-constructors");
    let compiled = |name: &str, early: &str, flags: &[&str]| {
        let (source, object) = (dir.join("early.c"), dir.join(name));
        let text = format!("int kept[4];\n{early}int read(int i) {{ return kept[i]; }}\n");
        fs::write(&source, text).unwrap();
        let compiled = Command::new("cc")
            .args(["-O2", "-fsanitize=address", "-c", "-o"])
            .args([&object, &source])
            .args(flags)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&compiled.stderr);
        assert!(compiled.status.success(), "{stderr}");
        constructor_sections(&object, true)
    };
    let early = "__attribute__((constructor(99))) static void early(void) { kept[0] = 1; }\n";
    let shared = "__attribute__((constructor(99))) void early(void) { kept[0] = 1; }\n";
    let mixed = "void __asan_init(void);\n__attribute__((constructor(99))) static void mixed(void) { __asan_init(); kept[0] = 1; }\n";
    let later = "__attribute__((constructor(101))) static void later(void) { kept[0] = 1; }\n";
    for flags in [&[][..], &["-ffunction-sections"]] {
        assert_eq!(compiled("none.o", "", flags), [] as [&str; 0], "{flags:?}");
        assert_eq!(
            compiled("later.o", later, flags),
            [".init_array.00101"],
            "{flags:?}"
        );
        for plain in [early, shared, mixed] {
            let left = compiled("early.o", plain, flags);
            assert!(
                left.iter().any(|name| name == SANITIZER_CONSTRUCTOR),
                "{flags:?}: {left:?}"
            );
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_entry_s_priority_100_is_below_each_constructor_priority_of_the_linked_archives() {
    let out = judged_output();
    let entry = own_constructor_sections(&out.join("libspdk_sys_cpu.a"));
    assert_eq!(entry, [".init_array.00100"]);
    let mut archives: Vec<PathBuf> = fs::read_dir(out.join("archives"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    archives.sort();
    let mut lowest = u32::MAX;
    for archive in &archives {
        for section in own_constructor_sections(archive) {
            let priority = match section.strip_prefix(".init_array") {
                Some("") => Some(u32::MAX),
                Some(numbered) => numbered.strip_prefix('.').and_then(|n| n.parse().ok()),
                None => None,
            }
            .unwrap_or_else(|| panic!("{}: {section} states no priority", archive.display()));
            assert!(priority > 100, "{}: {section}", archive.display());
            lowest = lowest.min(priority);
        }
    }
    assert_eq!(
        lowest, 101,
        "DPDK's RTE_PRIORITY_LOG is the lowest in {archives:?}"
    );
}
