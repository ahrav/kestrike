//! The CPU comparison of `native/cpu.c`, held to one `AT_HWCAP` word a case: the refusal names each listed
//! feature the word lacks, and a word with every listed feature gets no line.

use std::ffi::{c_char, c_ulong};
use std::string::String;
use std::vec;
use std::vec::Vec;

unsafe extern "C" {
    fn spdk_sys_cpu_gate_line(
        hwcap: c_ulong,
        program: *const c_char,
        line: *mut c_char,
        capacity: usize,
    ) -> usize;
}

/// Each feature `native/cpu.c` judges: the kernel's name for it in `/proc/cpuinfo` and its bit of `AT_HWCAP`
/// in the kernel's `asm/hwcap.h`.
const FEATURES: [(&str, c_ulong); 8] = [
    ("asimd", 1 << 1),
    ("aes", 1 << 3),
    ("pmull", 1 << 4),
    ("sha1", 1 << 5),
    ("sha2", 1 << 6),
    ("crc32", 1 << 7),
    ("atomics", 1 << 8),
    ("sve", 1 << 22),
];

const PROGRAM: &str = "kestrike-case";
const OPENING: &str = "kestrike-case: refused: this host's CPU lacks ";
const CLOSING: &str = "); start a build made on a host of this host's CPU\n";

/// The length `spdk_sys_cpu_gate_line` returns for `hwcap` and the bytes it wrote into `capacity` bytes.
fn refusal(hwcap: c_ulong, capacity: usize) -> (usize, String) {
    let mut line = vec![0_u8; capacity];
    // SAFETY: the program name is a NUL-terminated string, and `line` holds `capacity` writable bytes.
    let length = unsafe {
        spdk_sys_cpu_gate_line(
            hwcap,
            c"kestrike-case".as_ptr(),
            line.as_mut_ptr().cast(),
            capacity,
        )
    };
    line.truncate(length.min(capacity));
    (length, String::from_utf8(line).unwrap())
}

/// The feature names a whole refusal lists, in its order.
fn lacking(line: &str) -> Vec<&str> {
    let names = line
        .strip_prefix(OPENING)
        .and_then(|rest| rest.split_once(", which the native install "))
        .map(|(names, _)| names)
        .unwrap_or_else(|| panic!("the refusal has another form: {line:?}"));
    names.split(", ").collect()
}

#[test]
fn a_cpu_with_every_feature_gets_no_line() {
    assert_eq!(refusal(c_ulong::MAX, 512), (0, String::new()));
}

#[test]
fn a_cpu_with_no_feature_is_refused_with_the_program_the_core_and_the_act() {
    let (length, line) = refusal(0, 512);
    assert_eq!(length, line.len(), "512 bytes hold the whole refusal");
    assert!(line.starts_with(OPENING), "{line:?}");
    assert!(line.ends_with(CLOSING), "{line:?}");
    assert!(
        line.contains(" this executable links is compiled for ("),
        "{line:?}"
    );
    let listed = lacking(&line);
    assert!(
        listed.contains(&"asimd"),
        "every AArch64 build of DPDK lists Advanced SIMD: {listed:?}"
    );
    for name in &listed {
        assert!(
            FEATURES.iter().any(|(known, _)| known == name),
            "{name} is no feature of the comparison"
        );
    }
}

#[test]
fn a_cpu_that_lacks_one_listed_feature_is_refused_with_that_feature_alone() {
    let listed = lacking(&refusal(0, 512).1)
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
    for (name, bit) in FEATURES {
        let (length, line) = refusal(!bit, 512);
        if listed.iter().any(|listed| listed == name) {
            assert_eq!(lacking(&line), [name], "{line:?}");
            assert!(line.ends_with(CLOSING), "{line:?}");
        } else {
            assert_eq!(length, 0, "the install lists no {name}: {line:?}");
        }
    }
}

#[test]
fn a_refusal_longer_than_its_buffer_is_cut_and_reports_its_whole_length() {
    let (whole_length, whole) = refusal(0, 512);
    let (length, cut) = refusal(0, PROGRAM.len() + 4);
    assert_eq!(length, whole_length);
    assert_eq!(cut, whole[..PROGRAM.len() + 4]);
    assert_eq!(refusal(0, 0), (whole_length, String::new()));
}

/// The section type of `.preinit_array` in an ELF section header, `SHT_PREINIT_ARRAY`.
const PREINIT_ARRAY: u32 = 16;

/// The byte sizes of this executable's `SHT_PREINIT_ARRAY` sections, read from its ELF64 section headers.
fn preinit_array_sizes() -> Vec<u64> {
    let elf = std::fs::read("/proc/self/exe").unwrap();
    let word = |at: usize| u64::from_le_bytes(elf[at..at + 8].try_into().unwrap());
    let half = |at: usize| usize::from(u16::from_le_bytes(elf[at..at + 2].try_into().unwrap()));
    assert_eq!(&elf[..6], b"\x7fELF\x02\x01", "a little-endian ELF64 file");
    let headers = usize::try_from(word(0x28)).unwrap();
    let (size, count) = (half(0x3a), half(0x3c));
    (0..count)
        .map(|index| headers + index * size)
        .filter(|at| u32::from_le_bytes(elf[at + 4..at + 8].try_into().unwrap()) == PREINIT_ARRAY)
        .map(|at| word(at + 0x20))
        .collect()
}

#[test]
fn the_executable_holds_one_entry_that_runs_ahead_of_its_constructors() {
    assert_eq!(
        preinit_array_sizes(),
        [8],
        "one section of one pointer: the comparison's entry"
    );
}
