use std::ffi::{CStr, c_char, c_int, c_uint, c_ulong};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::string::String;
use std::vec::Vec;
use std::{format, fs, vec};

use crate::generated_tests::install_answers;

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
}

/// Linux's numbers for `SIGPIPE`, `SIG_DFL` and `RLIMIT_FSIZE`.
const SIGPIPE: c_int = 13;
const SIG_DFL: usize = 0;
const RLIMIT_FSIZE: c_int = 1;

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

/// Neoverse V1 implements Armv8.4-A and Neoverse V2 Armv9.0-A, so both hold FEAT_LSE (`atomics`)
/// and FEAT_LRCPC2 (`ilrcpc`).
const ARMV8_4_CORES: [&str; 2] = ["neoverse-v1", "neoverse-v2"];

const PROGRAM: &CStr = c"kestrike-case";

/// `install` returns the `-mcpu` core of the install's flags and the required features: the names
/// the installed `rte_build_config.h` lists, plus `atomics` and `ilrcpc` for a core of
/// [`ARMV8_4_CORES`].
fn install() -> (String, Vec<(&'static str, c_ulong)>) {
    let answers = install_answers();
    let core = answers
        .cflags
        .iter()
        .find_map(|flag| flag.strip_prefix("-mcpu="))
        .unwrap_or_else(|| panic!("the install's flags name no core: {:?}", answers.cflags));
    assert!(ARMV8_4_CORES.contains(&core), "no rule for the core {core}");
    let header = Path::new(&answers.includedir).join("rte_build_config.h");
    let text = fs::read_to_string(&header).unwrap();
    let listed = text
        .lines()
        .find_map(|line| line.strip_prefix("#define RTE_COMPILE_TIME_CPUFLAGS "))
        .unwrap_or_else(|| panic!("{} lists no features", header.display()));
    let mut names = vec!["atomics", "ilrcpc"];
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
    (String::from(core), required.collect())
}

/// `refusal_of` returns the line for [`PROGRAM`] on a CPU that lacks `lacking`, for an install
/// compiled for `core`.
fn refusal_of(lacking: &[&str], core: &str) -> String {
    format!(
        "kestrike-case: refused: this host's CPU lacks {}, which the native install in this \
         process is compiled for ({core}); start a build made on a host of this host's CPU\n",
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
            assert_eq!(line, refusal_of(&[name], &core));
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
    assert_eq!(refusal(0, 512).1, refusal_of(&names, &core));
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
    let ilrcpc = FEATURES
        .iter()
        .find(|(name, _)| *name == "ilrcpc")
        .unwrap()
        .1;
    let word = match stated.to_str() {
        Some("zero") => 0,
        Some("whole") => whole(&required),
        Some("ilrcpc") => whole(&required) & !ilrcpc,
        Some("closed-pipe") => {
            // SAFETY: `SIG_DFL` is a valid disposition for `SIGPIPE`.
            unsafe { signal(SIGPIPE, SIG_DFL) };
            whole(&required) & !ilrcpc
        }
        Some("file-limit") => {
            // SAFETY: the limit is a readable pair of the soft and the hard limit.
            assert_eq!(unsafe { setrlimit(RLIMIT_FSIZE, &[0, 0]) }, 0);
            whole(&required) & !ilrcpc
        }
        other => panic!("{other:?} states no word"),
    };
    // SAFETY: the program name is a NUL-terminated string.
    unsafe { spdk_sys_cpu_gate(word, PROGRAM.as_ptr()) };
}

/// `gate_child` runs [`CHILD`] with [`WORD`] set to `word` and returns the exit code, whether
/// standard output holds `1 passed`, and standard error.
fn gate_child(word: &str) -> (Option<i32>, bool, String) {
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", CHILD, "--test-threads=1", "--nocapture"])
        .env(WORD, word)
        .output()
        .unwrap();
    let passed = String::from_utf8_lossy(&output.stdout).contains("1 passed");
    let stderr = String::from_utf8(output.stderr).unwrap();
    (output.status.code(), passed, stderr)
}

#[test]
fn the_gate_ends_a_process_whose_cpu_lacks_ilrcpc_with_the_line_alone_at_status_126() {
    let (core, _) = install();
    let refused = (Some(126), false, refusal_of(&["ilrcpc"], &core));
    assert_eq!(gate_child("ilrcpc"), refused);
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
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", CHILD, "--test-threads=1", "--nocapture"])
            .env(WORD, word)
            .stderr(stderr)
            .output()
            .unwrap();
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

fn constructor_sections(file: &Path) -> Vec<String> {
    let listed = Command::new("readelf")
        .args(["-S", "-W"])
        .arg(file)
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&listed.stderr);
    assert!(listed.status.success(), "{}: {stderr}", file.display());
    let kinds = [".init_array", ".preinit_array", ".ctors"];
    String::from_utf8(listed.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| line.split_once("] ")?.1.split_whitespace().next())
        .filter(|name| kinds.iter().any(|kind| name.starts_with(kind)))
        .map(String::from)
        .collect()
}

#[test]
fn the_entry_s_priority_100_is_below_each_constructor_priority_of_the_linked_archives() {
    let out = Path::new(env!("OUT_DIR"));
    let entry = constructor_sections(&out.join("libspdk_sys_cpu.a"));
    assert_eq!(entry, [".init_array.00100"]);
    let mut archives: Vec<PathBuf> = fs::read_dir(out.join("archives"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    archives.sort();
    let mut lowest = u32::MAX;
    for archive in &archives {
        for section in constructor_sections(archive) {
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
