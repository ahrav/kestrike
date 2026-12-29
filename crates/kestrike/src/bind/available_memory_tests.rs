//! `Host::available_memory` converts the `MemAvailable` count in `proc/meminfo` from kB to bytes.
//! `Host::available_memory` requires a regular file of at most `STATUS_BYTES` bytes containing exactly one
//! well-formed `MemAvailable` line.

use std::fs;
use std::io::ErrorKind;

use super::fixture::Fixture;
use super::host::{Host, STATUS_BYTES};

fn reading(text: &[u8]) -> Result<u64, ErrorKind> {
    let fixture = Fixture::new(512);
    fs::write(fixture.host.proc.join("meminfo"), text).unwrap();
    fixture
        .host
        .available_memory()
        .map_err(|error| error.kind())
}

/// The largest `MemAvailable` count that fits in a `u64` after conversion to bytes is 2^54 - 1 kB.
#[test]
fn the_available_memory_is_the_memavailable_count_times_1024() {
    let text = "MemTotal:       16000000 kB\nMemFree:          200000 kB\nMemAvailable:    2359296 kB\n\
                Buffers:            1024 kB\nHugePages_Total:      16\nHugepagesize:       2048 kB\n";
    assert_eq!(
        reading(text.as_bytes()),
        Ok(2_415_919_104),
        "a reader that returns the count unscaled, or MemFree or MemTotal, returns another number"
    );
    assert_eq!(reading(b"MemAvailable: 0 kB\n"), Ok(0));
    let most = "MemAvailable: 18014398509481983 kB\n";
    assert_eq!(reading(most.as_bytes()), Ok(18_446_744_073_709_550_592));
    let past = "MemAvailable: 18014398509481984 kB\n";
    assert_eq!(
        reading(past.as_bytes()),
        Err(ErrorKind::InvalidData),
        "a reader whose multiplication wraps or saturates returns a number"
    );
}

/// `Host::available_memory` requires exactly one well-formed `MemAvailable` line and reports violations as
/// `InvalidData`.
#[test]
fn a_text_without_one_well_formed_memavailable_line_is_rejected() {
    let rejected: [(&str, &[u8]); 13] = [
        ("an empty text", b""),
        (
            "no MemAvailable line, which a fallback to MemFree or MemTotal reads",
            b"MemTotal: 16 kB\nMemFree: 8 kB\n",
        ),
        (
            "two lines, which a first match or a last match reads",
            b"MemAvailable: 8 kB\nMemAvailable: 8 kB\n",
        ),
        ("megabytes", b"MemAvailable: 8 MB\n"),
        ("no unit", b"MemAvailable: 8\n"),
        ("no count", b"MemAvailable:  kB\n"),
        ("a plus sign", b"MemAvailable: +8 kB\n"),
        ("a minus sign", b"MemAvailable: -8 kB\n"),
        ("a fraction", b"MemAvailable: 8.5 kB\n"),
        ("a radix prefix", b"MemAvailable: 0x8 kB\n"),
        ("no space before the unit", b"MemAvailable: 8kB\n"),
        (
            "the name inside a longer line",
            b" MemAvailable: 8 kB\nMemAvailableNow: 8 kB\n",
        ),
        (
            "bytes outside UTF-8",
            b"MemTotal: \xff kB\nMemAvailable: 8 kB\n",
        ),
    ];
    for (row, text) in rejected {
        assert_eq!(reading(text), Err(ErrorKind::InvalidData), "{row}");
    }
}

#[test]
fn an_absent_meminfo_and_a_directory_under_its_name_are_rejected() {
    let unreadable =
        "a reader that maps an unreadable source to zero bytes, or to enough, returns a number";
    let fixture = Fixture::new(512);
    let absent = fixture.host.available_memory();
    assert_eq!(
        absent.map_err(|error| error.kind()),
        Err(ErrorKind::NotFound),
        "{unreadable}"
    );
    fs::create_dir(fixture.host.proc.join("meminfo")).unwrap();
    let directory = fixture.host.available_memory();
    assert_eq!(
        directory.map_err(|error| error.kind()),
        Err(ErrorKind::InvalidInput),
        "{unreadable}"
    );
}

#[test]
fn a_meminfo_above_the_read_bound_is_rejected_and_one_at_the_bound_is_read() {
    let mut text = b"MemAvailable: 8 kB\n".to_vec();
    text.resize(usize::try_from(STATUS_BYTES).unwrap(), b'\n');
    assert_eq!(reading(&text), Ok(8 * 1024));
    text.push(b'\n');
    assert_eq!(
        reading(&text),
        Err(ErrorKind::InvalidData),
        "a reader that parses the bound's prefix of a longer text returns 8,192"
    );
}

#[test]
fn the_running_host_s_available_memory_reads_within_its_total() {
    let available = Host::system().available_memory().unwrap();
    let meminfo = fs::read_to_string("/proc/meminfo").unwrap();
    let total = Host::meminfo_bytes(&meminfo, "MemTotal").unwrap();
    assert!(available <= total, "{available} of {total}");
}
