use super::{filled, reserved, target};
use crate::heap::asked;

/// `asked` measures the allocator requests during `filled`; `reserved` runs before the
/// measurement.
#[test]
fn a_source_two_bytes_past_its_reported_length_is_refused_inside_the_reservation() {
    let mut refusals = Vec::new();
    for length in [3_usize, 31, 1 << 16] {
        let source = vec![7_u8; length + 2];
        let reported = length as u64;
        let bytes = reserved(length).expect("reserved");
        let (grown, bytes_asked) = asked(|| filled(&source[..], bytes, reported));
        let refused = grown.expect_err("the source grew").to_string();
        assert_eq!(
            refused,
            "the file yields more bytes than the length it reported"
        );
        refusals.push(bytes_asked);
        let bytes = reserved(length).expect("reserved");
        let (whole, bytes_asked) = asked(|| filled(&source[..length], bytes, reported));
        assert_eq!(whole.expect("the source reads"), source[..length]);
        assert_eq!(bytes_asked, 0, "a source of {length} bytes");
        let bytes = reserved(length).expect("reserved");
        let shrunk = filled(&source[..length - 1], bytes, reported);
        let refused = shrunk.expect_err("the source shrank").to_string();
        assert_eq!(
            refused,
            "the file yields fewer bytes than the length it reported"
        );
    }
    assert!(refusals[0] < 1024, "{refusals:?}");
    assert_eq!(refusals, [refusals[0]; 3]);
}

#[test]
fn a_file_cut_between_its_status_and_its_read_is_refused() {
    use std::io::{Seek, Write};
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_TMPFILE)
        .open(std::env::temp_dir())
        .expect("a file with no name");
    file.write_all(&[7; 4096]).expect("written");
    file.rewind().expect("rewound");
    let reported = file.metadata().expect("the status").len();
    assert_eq!(reported, 4096);
    file.set_len(1024).expect("cut");
    let cut = filled(&file, reserved(4096).expect("reserved"), reported);
    let refused = cut.expect_err("the file was cut").to_string();
    assert_eq!(
        refused,
        "the file yields fewer bytes than the length it reported"
    );
    file.set_len(4096).expect("extended");
    file.rewind().expect("rewound");
    let whole = filled(&file, reserved(4096).expect("reserved"), reported);
    assert_eq!(whole.expect("the file reads").len(), 4096);
}

#[test]
fn the_target_is_64_bit_linux_on_x86_64_or_aarch64() {
    assert!(target("linux", "x86_64", 64) && target("linux", "aarch64", 64));
    for (os, arch, bits) in [
        ("linux", "x86_64", 32),
        ("linux", "aarch64", 32),
        ("linux", "riscv64", 64),
        ("macos", "aarch64", 64),
    ] {
        assert!(!target(os, arch, bits), "{os} {arch} {bits}");
    }
}

#[cfg(target_pointer_width = "64")]
#[test]
fn a_usage_fault_states_its_cause_and_the_usage_lines_of_its_subcommand() {
    use super::{fault, helps};
    let usage = "usage: tool one --a FILE\n       tool two --b FILE\n                --c FILE\n       \
                 tool two --d FILE\n       tool --help\nA sentence.\n       tool three";
    let args = |words: &[&str]| -> Vec<std::ffi::OsString> {
        words.iter().map(std::ffi::OsString::from).collect()
    };
    let every = "tool: why\nusage: tool one --a FILE\n       tool two --b FILE\n                --c \
                 FILE\n       tool two --d FILE\n       tool --help\n";
    let cases: [(&[&str], &str); 7] = [
        (&["one", "--x"], "tool: why\nusage: tool one --a FILE\n"),
        (
            &["two"],
            "tool: why\nusage: tool two --b FILE\n                --c FILE\n       tool two --d FILE\n",
        ),
        (&["--help", "--help"], "tool: why\nusage: tool --help\n"),
        (&[], every),
        (&["three"], every),
        (&["tool"], every),
        (&["on"], every),
    ];
    for (words, text) in cases {
        assert_eq!(fault("tool", usage, &args(words), "why"), text, "{words:?}");
    }
    assert!(helps("linux", "aarch64", &args(&["--help"])));
    let others: [(&str, &[&str]); 5] = [
        ("macos", &["--help"]),
        ("linux", &["--help", "--help"]),
        ("linux", &["one", "--help"]),
        ("linux", &["-h"]),
        ("linux", &[]),
    ];
    for (os, words) in others {
        assert!(!helps(os, "aarch64", &args(words)), "{os}: {words:?}");
    }
}

const PAIRS: [(&str, &str, bool); 7] = [
    ("linux", "x86_64", true),
    ("linux", "aarch64", true),
    ("linux", "riscv64", false),
    ("linux", "x86", false),
    ("macos", "aarch64", false),
    ("macos", "x86_64", false),
    ("windows", "x86_64", false),
];

#[cfg(not(target_pointer_width = "64"))]
#[test]
fn a_pointer_narrower_than_64_bits_supports_no_pair() {
    for (os, arch, _) in PAIRS {
        assert!(!super::supported(os, arch), "{os} on {arch}");
    }
}

/// These cases hold where a pointer has 64 bits: `supported` is true for Linux on aarch64, and
/// `u64::MAX / 2` fits a `usize`.
#[cfg(target_pointer_width = "64")]
mod on_64_bit_pointers {
    use std::path::Path;

    use super::super::{open_on, reserved, supported};
    use super::PAIRS;

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn the_read_of_a_regular_file_asks_the_allocator_for_its_length_plus_one_byte_alone() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let length = std::fs::metadata(&path).expect("the manifest stands").len();
        let length = usize::try_from(length).expect("the length fits a usize");
        let (read, bytes_asked) = crate::heap::asked(|| super::super::file(&path, 1 << 20));
        let read = read.expect("the manifest reads");
        assert_eq!((read.len(), read.capacity()), (length, length + 1));
        assert_eq!(bytes_asked, length + 1);
        let status = Path::new("/proc/self/status");
        let reported = std::fs::metadata(status).expect("the process status stands");
        assert!(reported.is_file() && reported.len() == 0);
        let refused = super::super::file(status, 1 << 20).expect_err("more bytes than reported");
        assert_eq!(
            refused,
            "the file yields more bytes than the length it reported"
        );
    }

    #[test]
    fn a_64_bit_pointer_supports_linux_on_x86_64_and_aarch64_alone() {
        for (os, arch, admitted) in PAIRS {
            assert_eq!(supported(os, arch), admitted, "{os} on {arch}");
        }
    }

    #[test]
    fn the_open_refuses_another_target_before_it_opens_the_path() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        for (os, arch) in [("macos", "aarch64"), ("linux", "riscv64")] {
            let refused = open_on(&path, os, arch).expect_err("another target is refused");
            assert_eq!(refused.kind(), std::io::ErrorKind::Unsupported);
        }
        assert!(open_on(&path, "linux", "aarch64").is_ok());
        let absent = path.with_file_name("no-such-file");
        let refused = open_on(&absent, "macos", "aarch64").expect_err("refused");
        assert_eq!(refused.kind(), std::io::ErrorKind::Unsupported);
        let opened = open_on(&absent, "linux", "aarch64").expect_err("no such file");
        assert_eq!(opened.kind(), std::io::ErrorKind::NotFound);
    }

    /// A length of `isize::MAX` asks for `isize::MAX + 1` bytes. `Vec::try_reserve_exact` fails
    /// that request in its capacity check, ahead of the allocator, and `reserved` returns the
    /// failure as `ErrorKind::OutOfMemory`.
    #[test]
    fn a_reservation_above_the_largest_capacity_of_a_vector_reads_as_out_of_memory() {
        let largest = usize::try_from(isize::MAX).expect("isize::MAX fits a usize");
        let refused = reserved(largest).expect_err("the reservation is refused");
        assert_eq!(refused.kind(), std::io::ErrorKind::OutOfMemory);
        let small = reserved(10).expect("reserved");
        assert!(small.capacity() >= 11 && small.is_empty());
    }
}
