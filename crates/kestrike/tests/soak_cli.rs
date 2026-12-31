//! `kestrike-soak` refuses a usage error before it touches the mappings
//! record or the hardware. These tests spawn the binary, so they run in
//! their own test process.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]
#![allow(
    clippy::disallowed_methods,
    reason = "these integration tests launch the host soak tool"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[path = "../src/scratch.rs"]
#[allow(
    dead_code,
    reason = "the soak run's state-directory rule admits a private base alone, so this target makes its directories under the base `scratch()` prepares"
)]
mod scratch;

#[path = "../src/bind/local_fs.rs"]
#[allow(
    dead_code,
    reason = "`scratch` reads the file system type only in the base walks, which this target leaves unused"
)]
mod local_fs;

#[path = "support/bus_fault.rs"]
mod bus_fault;

#[path = "support/format_set_word.rs"]
mod format_set_word;

#[path = "support/format_set_refusal.rs"]
mod format_set_refusal;

#[path = "support/file_size_limit.rs"]
mod file_size_limit;

/// A fresh 0700 state directory under a unique name in a private parent, created exclusively so the test owns
/// everything under it; the run's state-directory rule admits it, and dropping the guard removes it.
fn scratch(name: &str) -> Scratch {
    use std::os::unix::fs::MetadataExt;
    let base = std::env::var_os("HOME")
        .map_or_else(|| std::env::current_dir().unwrap(), PathBuf::from)
        .join(".tmp/kestrike-soak-cli-tests");
    let owner = fs::metadata("/proc/self").unwrap().uid();
    kestrike::bind::prepare_state_dir(&base, owner).unwrap();
    Scratch(scratch::own_dir(&base, name, 0o700))
}

/// The state directory [`scratch`] made, removed when the guard drops. This `Scratch` stays apart from the tools
/// crate's checked helper: that helper is test-build code of the tools crate, and this crate has no dependency
/// edge to it.
struct Scratch(PathBuf);

impl std::ops::Deref for Scratch {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn soak_command(mappings: &Path, receipt: &Path, seconds: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-soak"));
    command
        .env_clear()
        .env("KESTRIKE_MAPPINGS", mappings)
        .env("KESTRIKE_SOAK_RECEIPT", receipt)
        .env("KESTRIKE_SOAK_SECONDS", seconds)
        .env("KESTRIKE_N_REG", "3")
        .env("KESTRIKE_N_RESV", "2")
        .env("KESTRIKE_T_REPORT", "10")
        .env("KESTRIKE_T_PA", "20")
        .env("KESTRIKE_N_RETRY", "1")
        .env("KESTRIKE_SERVING_WINDOW_US", "1000")
        .env("KESTRIKE_REPORT_PERIOD_US", "100")
        .env("KESTRIKE_CLOCK_ERROR_US", "0");
    command
}

fn soak(mappings: &Path, receipt: &Path, seconds: &str) -> Output {
    soak_command(mappings, receipt, seconds).output().unwrap()
}

#[path = "support/version.rs"]
#[allow(
    dead_code,
    reason = "this target expects the lines of its own binary's formats alone"
)]
mod version;

fn formats() -> [String; 9] {
    use kestrike::failover::rollout::Family;
    [
        version::both(Family::ShardRecord),
        version::both(Family::CoveragePage),
        version::reads(Family::HostRecord),
        version::both(Family::RecordHeader),
        "family=RecoveryBlock reads=32772-32773 writes=32772-32773".to_owned(),
        version::both(Family::Watermark),
        version::reads(Family::Assignment),
        version::writes(Family::ClockContract),
        version::reads(Family::Mappings),
    ]
}

/// `kestrike-soak format-set` prints the set the soak program's build declares, under the SHA-256 of its own
/// file, and exits 0 with an empty environment: it reads no variable, names no mappings file and reaches no
/// device, and the inspector's `format-compare` reads the set. A copy that may not read its own file prints
/// no set and ends 2. A word behind `format-set` other than `--version` and `-V`, which answer the version,
/// is refused with status 2, no set and the program's one line for a word it does not take, which quotes
/// that word, also where the line cannot be written, on a device that takes no byte and at the process's
/// file size limit. `format-set` takes precedence over `KESTRIKE_DEVICE_ACCEPTANCE=1`: the run prints the
/// same set and exits 0 with an empty standard error. Ahead of that run the first run's text is held to
/// [`declared_set`], whose digest the case computes over the executable's bytes, so both runs are held to the
/// one executable's digest by a hash made outside the program and outside the helper. `build` ends 2 with an
/// empty standard output and, on standard error, the line that quotes it.
#[test]
fn format_set_prints_the_soak_program_s_set_and_reads_no_variable() {
    let soak: &Path = env!("CARGO_BIN_EXE_kestrike-soak").as_ref();
    let set = format_set_word::printed_set(soak, "kestrike-soak");
    format_set_word::read_by_format_compare(env!("CARGO_BIN_EXE_kestrike-inspect").as_ref(), &set);
    format_set_word::an_unread_executable_prints_no_set(soak, "kestrike-soak");
    format_set_refusal::ends_2_where_standard_error_takes_no_byte(soak);
    let refused = Command::new(soak)
        .env_clear()
        .args(["format-set", "format-set"])
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(2));
    assert_eq!(refused.stdout, b"");
    assert_eq!(
        String::from_utf8_lossy(&refused.stderr),
        refused_word("\"format-set\"")
    );
    assert_eq!(
        set,
        declared_set(),
        "the first run's set states the digest of the executable's bytes as the case hashes them"
    );
    let selected = Command::new(soak)
        .env_clear()
        .env("KESTRIKE_DEVICE_ACCEPTANCE", "1")
        .arg("format-set")
        .output()
        .unwrap();
    assert_eq!(
        (
            selected.status.code(),
            String::from_utf8_lossy(&selected.stdout),
            String::from_utf8_lossy(&selected.stderr)
        ),
        (Some(0), set.as_str().into(), "".into()),
        "format-set beside KESTRIKE_DEVICE_ACCEPTANCE=1 prints the set of the empty environment; a selector \
         read ahead of the word ends 2 on the acceptance mode's usage line"
    );
    let unknown = Command::new(soak)
        .env_clear()
        .arg("build")
        .output()
        .unwrap();
    assert_eq!(
        (
            unknown.status.code(),
            String::from_utf8_lossy(&unknown.stdout),
            String::from_utf8_lossy(&unknown.stderr)
        ),
        (Some(2), "".into(), refused_word("\"build\"").into()),
        "build is refused by the line that quotes it; a selector that takes it as a second spelling of \
         format-set prints the set"
    );
}

#[test]
fn a_bus_fault_outside_every_mapped_bar_ends_the_program_by_sigbus() {
    let dir = scratch("bus-fault");
    bus_fault::a_bus_fault_at_exit_ends_the_program_by_sigbus(
        &dir,
        env!("CARGO_BIN_EXE_kestrike-soak"),
    );
}

#[test]
fn a_zero_second_run_is_a_usage_error_before_the_receipt_exists() {
    let dir = scratch("zero");
    let receipt = dir.join("receipt");
    let output = soak(&dir.join("absent-mappings"), &receipt, "0");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("KESTRIKE_SOAK_SECONDS"), "{stderr}");
    assert!(!receipt.exists(), "no receipt for a refused run");
}

#[test]
fn each_invalid_input_exits_2_on_a_line_that_names_its_bound_ahead_of_the_owner_lock() {
    let dir = scratch("bounds");
    let mappings = dir.join("mappings");
    let reservation = "kestrike-soak: reservation inputs: invalid";
    let serving = "kestrike-soak: serving inputs: invalid";
    let rows = [
        (
            "KESTRIKE_N_REG",
            "4095",
            format!(
                "{reservation} KESTRIKE_N_REG: a count of 1 to 4094 registrants, whose Extended Report of 64 + 64 * (KESTRIKE_N_REG + 1) bytes fits the driver's largest command of 262144 bytes, and at least 8 for a conclusive Report; the attach also refuses a Report above the largest transfer the device grants"
            ),
        ),
        (
            "KESTRIKE_N_RESV",
            "3",
            format!("{reservation} KESTRIKE_N_RESV: a count of exactly 2 reservation commands"),
        ),
        (
            "KESTRIKE_T_REPORT",
            "0",
            format!(
                "{reservation} KESTRIKE_T_REPORT: 1 to 18446744073709551615 microseconds of the boot clock"
            ),
        ),
        (
            "KESTRIKE_T_PA",
            "0",
            format!(
                "{reservation} KESTRIKE_T_PA: 1 to 18446744073709551615 microseconds of the boot clock"
            ),
        ),
        (
            "KESTRIKE_N_RETRY",
            "0",
            format!("{serving} KESTRIKE_N_RETRY: a count of 1 to 4294967295"),
        ),
        (
            "KESTRIKE_N_RETRY",
            "4294967296",
            format!("{serving} KESTRIKE_N_RETRY: a count of 1 to 4294967295"),
        ),
        (
            "KESTRIKE_T_PA",
            "18446744073709551616",
            format!(
                "{reservation} KESTRIKE_T_PA: 1 to 18446744073709551615 microseconds of the boot clock"
            ),
        ),
        (
            "KESTRIKE_REPORT_PERIOD_US",
            "18446744073709551615",
            format!(
                "{serving} KESTRIKE_REPORT_PERIOD_US, KESTRIKE_T_REPORT or KESTRIKE_CLOCK_ERROR_US: max(KESTRIKE_REPORT_PERIOD_US, KESTRIKE_T_REPORT) + KESTRIKE_T_REPORT + KESTRIKE_CLOCK_ERROR_US stays below 18446744073709551615 microseconds, so that a KESTRIKE_SERVING_WINDOW_US above it exists"
            ),
        ),
        (
            "KESTRIKE_SERVING_WINDOW_US",
            "110",
            format!(
                "{serving} KESTRIKE_SERVING_WINDOW_US: microseconds of the boot clock above max(KESTRIKE_REPORT_PERIOD_US, KESTRIKE_T_REPORT) + KESTRIKE_T_REPORT + KESTRIKE_CLOCK_ERROR_US, up to 18446744073709551615"
            ),
        ),
        (
            "KESTRIKE_REPORT_PERIOD_US",
            "0",
            format!(
                "{serving} KESTRIKE_REPORT_PERIOD_US: 1 to 18446744073709551615 microseconds of the boot clock"
            ),
        ),
        (
            "KESTRIKE_CLOCK_ERROR_US",
            "-1",
            format!(
                "{serving} KESTRIKE_CLOCK_ERROR_US: 0 to 18446744073709551615 microseconds of the boot clock"
            ),
        ),
    ];
    for (name, value, line) in rows {
        let output = soak_command(&mappings, &dir.join("receipt"), "1")
            .env(name, value)
            .output()
            .unwrap();
        assert_eq!(
            (
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            ),
            (Some(2), format!("{line}\n").into()),
            "{name}={value}"
        );
        assert!(
            entries(&dir).is_empty(),
            "{name}={value}: {:?}",
            entries(&dir)
        );
    }
    let output = soak_command(&mappings, &dir.join("receipt"), "1")
        .env("KESTRIKE_CLOCK_ERROR_US", "7")
        .env("KESTRIKE_SERVING_WINDOW_US", "117")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.starts_with(&format!("{serving} KESTRIKE_SERVING_WINDOW_US: ")),
        "a window at the sum of its three terms: {stderr}"
    );
    use std::os::unix::ffi::OsStrExt;
    for (name, line) in [
        (
            "KESTRIKE_T_PA",
            format!(
                "{reservation} KESTRIKE_T_PA: 1 to 18446744073709551615 microseconds of the boot clock\n"
            ),
        ),
        (
            "KESTRIKE_CLOCK_ERROR_US",
            format!(
                "{serving} KESTRIKE_CLOCK_ERROR_US: 0 to 18446744073709551615 microseconds of the boot clock\n"
            ),
        ),
    ] {
        let output = soak_command(&mappings, &dir.join("receipt"), "1")
            .env(name, std::ffi::OsStr::from_bytes(b"7\xff"))
            .output()
            .unwrap();
        assert_eq!(
            (
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            ),
            (Some(2), line.into()),
            "{name} given bytes that are not UTF-8"
        );
    }
    assert!(entries(&dir).is_empty(), "{:?}", entries(&dir));
}

#[test]
fn the_largest_registrant_count_passes_the_input_checks_and_reaches_the_owner_lock() {
    let dir = scratch("largest-registrants");
    let output = soak_command(&dir.join("mappings"), &dir.join("receipt"), "1")
        .env("KESTRIKE_N_REG", "4094")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        entries(&dir).iter().any(|entry| entry == "bind.lock"),
        "the run took the owner lock: {:?}: {stderr}",
        entries(&dir)
    );
    assert!(
        stderr.contains("inputs in force: ") && stderr.contains("KESTRIKE_N_REG=4094 (given)"),
        "the run opened its receipt behind the input checks: {stderr}"
    );
}

#[test]
fn a_receipt_that_aliases_the_mappings_record_is_refused_before_truncation() {
    let dir = scratch("alias");
    let mappings = dir.join("mappings");
    fs::write(&mappings, b"the binding record").unwrap();
    let link = dir.join("receipt-link");
    std::os::unix::fs::symlink(&mappings, &link).unwrap();
    for receipt in [mappings.clone(), link] {
        let output = soak(&mappings, &receipt, "1");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(stderr.contains("KESTRIKE_SOAK_RECEIPT"), "{stderr}");
        assert_eq!(
            fs::read(&mappings).unwrap(),
            b"the binding record",
            "the mappings record keeps its bytes"
        );
    }
}

#[test]
fn a_mappings_path_that_is_not_the_state_directory_s_record_is_refused_before_the_receipt() {
    let dir = scratch("sibling");
    let record = dir.join("mappings");
    fs::write(&record, b"the binding record").unwrap();
    let sibling = dir.join("notes");
    fs::write(&sibling, b"a sibling file").unwrap();
    let output = soak(&sibling, &record, "1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("KESTRIKE_MAPPINGS"), "{stderr}");
    assert_eq!(fs::read(&record).unwrap(), b"the binding record");
}

#[test]
fn a_run_refused_the_owner_lock_leaves_the_active_receipt_untouched() {
    let dir = scratch("locked");
    let record = dir.join("mappings");
    fs::write(&record, b"the binding record").unwrap();
    let receipt = dir.join("receipt");
    fs::write(&receipt, b"{\"line\": \"the active run's evidence\"}\n").unwrap();
    let held = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("bind.lock"))
        .unwrap();
    held.try_lock().unwrap();
    let output = soak(&record, &receipt, "1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("owner lock"), "{stderr}");
    assert_eq!(
        fs::read(&receipt).unwrap(),
        b"{\"line\": \"the active run's evidence\"}\n",
        "the refused run wrote nothing to the active receipt"
    );
}

#[test]
fn a_run_refused_behind_the_receipt_s_open_keeps_the_receipt_of_an_earlier_run() {
    const EARLIER: &[u8] = b"{\"line\": \"an earlier run's evidence\"}\n";
    let rows: [(&str, Option<&[u8]>); 2] = [
        ("no mappings file", None),
        (
            "a mappings file that holds no mappings",
            Some(b"not a mappings record"),
        ),
    ];
    for (row, mappings) in rows {
        let dir = scratch("kept-receipt");
        let record = dir.join("mappings");
        if let Some(bytes) = mappings {
            fs::write(&record, bytes).unwrap();
        }
        let receipt = dir.join("receipt");
        fs::write(&receipt, EARLIER).unwrap();
        let output = soak(&record, &receipt, "1");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{row}: {stderr}");
        assert!(
            after_inputs(&stderr).starts_with("kestrike-soak: mappings: "),
            "{row}: the run opened the receipt and went on to the mappings: {stderr}"
        );
        assert_eq!(
            fs::read(&receipt).unwrap(),
            EARLIER,
            "{row}: the refused run leaves the earlier receipt's bytes"
        );
    }
}

#[test]
fn a_receipt_on_a_character_device_streams_without_truncation() {
    let dir = scratch("device");
    let record = dir.join("mappings");
    fs::write(&record, b"not a mappings record").unwrap();
    let output = soak(&record, Path::new("/dev/null"), "1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("mappings:"),
        "the receipt opened and the run went on to the record: {stderr}"
    );
}

#[test]
fn a_numeric_override_that_is_not_utf_8_is_a_usage_error() {
    use std::os::unix::ffi::OsStrExt;
    let dir = scratch("bytes");
    let output = Command::new(env!("CARGO_BIN_EXE_kestrike-soak"))
        .env_clear()
        .env("KESTRIKE_MAPPINGS", dir.join("mappings"))
        .env("KESTRIKE_SOAK_RECEIPT", dir.join("receipt"))
        .env("KESTRIKE_SOAK_SEED", std::ffi::OsStr::from_bytes(b"\xff7"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("[KESTRIKE_SOAK_SEED=<number; 1>]"),
        "{stderr}"
    );
}

#[test]
fn a_receipt_on_a_block_device_is_refused() {
    let Some(device) = fs::read_dir("/sys/block")
        .ok()
        .and_then(|entries| entries.flatten().next())
        .map(|entry| Path::new("/dev").join(entry.file_name()))
        .filter(|device| device.exists())
    else {
        eprintln!("this host exposes no block device; the check is unexercised here");
        return;
    };
    let dir = scratch("block");
    let record = dir.join("mappings");
    fs::write(&record, b"not a mappings record").unwrap();
    let output = soak(&record, &device, "1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("block device"), "{stderr}");
}

#[test]
fn missing_or_invalid_reservation_and_serving_inputs_preserve_the_receipt_before_locking() {
    let dir = scratch("reservation-inputs");
    let record = dir.join("mappings");
    let receipt = dir.join("receipt");
    fs::write(&record, b"the binding record").unwrap();
    fs::write(&receipt, b"the previous receipt").unwrap();
    for (name, invalid) in [
        ("KESTRIKE_N_REG", None),
        ("KESTRIKE_N_RESV", None),
        ("KESTRIKE_T_REPORT", None),
        ("KESTRIKE_T_PA", None),
        ("KESTRIKE_N_REG", Some("32768")),
        ("KESTRIKE_N_RESV", Some("3")),
        ("KESTRIKE_N_RESV", Some("4294967295")),
        ("KESTRIKE_N_RETRY", None),
        ("KESTRIKE_SERVING_WINDOW_US", None),
        ("KESTRIKE_REPORT_PERIOD_US", None),
        ("KESTRIKE_CLOCK_ERROR_US", None),
        ("KESTRIKE_N_RETRY", Some("0")),
        ("KESTRIKE_SERVING_WINDOW_US", Some("110")),
        ("KESTRIKE_REPORT_PERIOD_US", Some("0")),
        ("KESTRIKE_CLOCK_ERROR_US", Some("a microsecond")),
    ] {
        let mut command = soak_command(&record, &receipt, "1");
        if let Some(value) = invalid {
            command.env(name, value);
        } else {
            command.env_remove(name);
        }
        let output = command.output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(stderr.contains(name), "{stderr}");
        assert_eq!(fs::read(&record).unwrap(), b"the binding record");
        assert_eq!(fs::read(&receipt).unwrap(), b"the previous receipt");
        assert!(!dir.join("bind.lock").exists());
    }
}

#[test]
fn receipt_aliases_preserve_each_authority_file_before_truncation() {
    for name in ["host.key", "assignment", "authority"] {
        let dir = scratch(name);
        let mappings = dir.join("mappings");
        let record = dir.join(name);
        fs::write(&mappings, b"the binding record").unwrap();
        fs::write(&record, b"private authority bytes").unwrap();
        let symlink = dir.join("receipt-symlink");
        let hardlink = dir.join("receipt-hardlink");
        std::os::unix::fs::symlink(&record, &symlink).unwrap();
        fs::hard_link(&record, &hardlink).unwrap();
        for receipt in [record.clone(), symlink, hardlink] {
            let output = soak(&mappings, &receipt, "1");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(2), "{stderr}");
            assert!(stderr.contains("KESTRIKE_SOAK_RECEIPT"), "{stderr}");
            assert!(stderr.contains(name), "{stderr}");
            assert_eq!(fs::read(&record).unwrap(), b"private authority bytes");
        }
    }
}

#[test]
fn receipt_aliases_preserve_each_soak_store_record_before_truncation() {
    for name in ["shard-1", "page-1-0", "watermark"] {
        let dir = scratch(&format!("store-{name}"));
        let mappings = dir.join("mappings");
        fs::write(&mappings, b"the binding record").unwrap();
        fs::create_dir(dir.join("soak-store")).unwrap();
        let record = dir.join("soak-store").join(name);
        fs::write(&record, b"soak store bytes").unwrap();
        let symlink = dir.join("receipt-symlink");
        let hardlink = dir.join("receipt-hardlink");
        std::os::unix::fs::symlink(&record, &symlink).unwrap();
        fs::hard_link(&record, &hardlink).unwrap();
        for receipt in [record.clone(), symlink, hardlink] {
            let output = soak(&mappings, &receipt, "1");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(2), "{stderr}");
            assert!(stderr.contains("KESTRIKE_SOAK_RECEIPT"), "{stderr}");
            assert!(stderr.contains(name), "{stderr}");
            assert_eq!(fs::read(&record).unwrap(), b"soak store bytes");
        }
    }
}

#[test]
fn a_receipt_inside_the_soak_store_is_refused_before_it_is_created() {
    let dir = scratch("store-new");
    let mappings = dir.join("mappings");
    fs::write(&mappings, b"the binding record").unwrap();
    let store = dir.join("soak-store");
    fs::create_dir(&store).unwrap();
    let record = store.join("shard-1");
    fs::write(&record, b"soak store bytes").unwrap();
    for name in ["watermark", "shard-1.tmp", "fresh"] {
        let receipt = store.join(name);
        let output = soak(&mappings, &receipt, "1");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(stderr.contains("soak-store"), "{stderr}");
        assert!(
            !receipt.exists(),
            "{name}: no receipt stands after the refusal"
        );
        assert_eq!(fs::read(&record).unwrap(), b"soak store bytes");
    }
}

#[test]
fn a_receipt_naming_the_target_of_a_linked_soak_store_entry_is_refused() {
    let dir = scratch("store-link");
    let mappings = dir.join("mappings");
    fs::write(&mappings, b"the binding record").unwrap();
    let store = dir.join("soak-store");
    fs::create_dir(&store).unwrap();
    let target = dir.join("elsewhere");
    fs::write(&target, b"linked bytes").unwrap();
    std::os::unix::fs::symlink(&target, store.join("shard-1")).unwrap();
    let output = soak(&mappings, &target, "1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("soak-store/shard-1"), "{stderr}");
    assert_eq!(fs::read(&target).unwrap(), b"linked bytes");
}

#[test]
fn an_unlistable_soak_store_refuses_the_receipt_before_truncation() {
    let dir = scratch("store-unlistable");
    let mappings = dir.join("mappings");
    fs::write(&mappings, b"the binding record").unwrap();
    // A regular file in the store directory's place fails the listing for every user, root included.
    fs::write(dir.join("soak-store"), b"not a directory").unwrap();
    let receipt = dir.join("receipt");
    fs::write(&receipt, b"the previous receipt").unwrap();
    let output = soak(&mappings, &receipt, "1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("soak-store"), "{stderr}");
    assert_eq!(fs::read(&receipt).unwrap(), b"the previous receipt");
}

#[test]
fn a_receipt_through_a_dangling_link_is_refused_before_any_file_appears() {
    let dir = scratch("store-dangling");
    let mappings = dir.join("mappings");
    fs::write(&mappings, b"the binding record").unwrap();
    fs::create_dir(dir.join("soak-store")).unwrap();
    let target = dir.join("soak-store").join("shard-1");
    let link = dir.join("receipt-link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let output = soak(&mappings, &link, "1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("cannot be created: File exists"),
        "{stderr}"
    );
    assert!(!target.exists(), "the link's target stays absent");
}

#[test]
fn a_receipt_at_a_staging_name_is_refused_before_it_is_created() {
    let dir = scratch("staging");
    let mappings = dir.join("mappings");
    fs::write(&mappings, b"the binding record").unwrap();
    let staging = dir.join("authority.tmp");
    let output = soak(&mappings, &staging, "1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("authority.tmp"), "{stderr}");
    assert!(!staging.exists(), "no receipt stands after the refusal");
}

#[test]
fn a_receipt_at_the_legacy_name_of_a_kept_staging_entry_or_at_another_name_of_its_file_is_refused_before_truncation()
 {
    let dir = scratch("kept");
    let mappings = dir.join("mappings");
    fs::write(&mappings, b"the binding record").unwrap();
    let kept = dir.join("authority.tmp.legacy");
    fs::write(&kept, b"a kept record").unwrap();
    let outside = scratch("kept-receipts");
    let linked = outside.join("receipt");
    fs::hard_link(&kept, &linked).unwrap();
    for receipt in [kept.clone(), linked] {
        let output = soak(&mappings, &receipt, "1");
        let stderr = String::from_utf8_lossy(&output.stderr);
        let refusal = format!(
            "KESTRIKE_SOAK_RECEIPT names the authority.tmp.legacy record: kestrike-bind --move-kept keeps a staging entry under that name; give the receipt at {receipt:?} another path"
        );
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(stderr.contains(&refusal), "{stderr}");
        assert_eq!(
            fs::read(&kept).unwrap(),
            b"a kept record",
            "the kept entry keeps its bytes"
        );
    }
}

#[test]
fn a_state_directory_open_to_others_refuses_before_the_receipt() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("shared-state");
    let mappings = dir.join("mappings");
    fs::write(&mappings, b"the binding record").unwrap();
    fs::set_permissions(&*dir, fs::Permissions::from_mode(0o755)).unwrap();
    let receipt = dir.join("receipt");
    let output = soak(&mappings, &receipt, "1");
    fs::set_permissions(&*dir, fs::Permissions::from_mode(0o700)).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("state directory"), "{stderr}");
    assert!(
        !receipt.exists(),
        "no receipt opens before the state directory check"
    );
}

#[test]
fn an_unreadable_store_entry_refuses_the_receipt_before_truncation() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    // Root reads every entry whatever the directory's mode, so only another user reaches the refusal.
    if fs::metadata("/proc/self").unwrap().uid() == 0 {
        return;
    }
    let dir = scratch("store-unreadable");
    let mappings = dir.join("mappings");
    fs::write(&mappings, b"the binding record").unwrap();
    let store = dir.join("soak-store");
    fs::create_dir(&store).unwrap();
    let record = store.join("shard-1");
    fs::write(&record, b"soak store bytes").unwrap();
    let hardlink = dir.join("receipt-hardlink");
    fs::hard_link(&record, &hardlink).unwrap();
    fs::set_permissions(&store, fs::Permissions::from_mode(0o400)).unwrap();
    let output = soak(&mappings, &hardlink, "1");
    fs::set_permissions(&store, fs::Permissions::from_mode(0o700)).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("soak-store"), "{stderr}");
    assert_eq!(fs::read(&record).unwrap(), b"soak store bytes");
}

const IN_FORCE: &str = "kestrike-soak: inputs in force: mode soak; ";

#[track_caller]
fn after_inputs(stderr: &str) -> &str {
    stderr
        .split_once('\n')
        .filter(|(first, _)| first.starts_with(IN_FORCE))
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| panic!("the soak run's inputs line comes first: {stderr}"))
}

const ACCEPTANCE_USAGE: &str = "kestrike-soak: the device acceptance mode runs with KESTRIKE_DEVICE_ACCEPTANCE=1 and KESTRIKE_MAPPINGS naming the state directory's `mappings` file\n";

fn acceptance_command(selector: &str, mappings: Option<&Path>) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-soak"));
    command
        .env_clear()
        .env("KESTRIKE_DEVICE_ACCEPTANCE", selector);
    if let Some(mappings) = mappings {
        command.env("KESTRIKE_MAPPINGS", mappings);
    }
    command
}

fn acceptance(selector: &str, mappings: Option<&Path>) -> Output {
    acceptance_command(selector, mappings).output().unwrap()
}

/// Between the fork and the exec, the child sets `SIGXFSZ` to its default action, unblocks it and lowers its soft
/// file size limit to zero. Its standard error is the new regular file `name` of `dir`, so the first byte the child
/// writes there raises the signal. `capped` returns the child's status and the file's length.
fn capped(command: &mut Command, dir: &Path, name: &str) -> (std::process::ExitStatus, u64) {
    capped_on(command, dir, name, |command, errors| {
        command.stderr(errors);
    })
}

/// [`capped`] with the new regular file `name` of `dir` as the stream that `stream` gives it to: the child's
/// standard error, or its standard output.
fn capped_on(
    command: &mut Command,
    dir: &Path,
    name: &str,
    stream: impl FnOnce(&mut Command, fs::File),
) -> (std::process::ExitStatus, u64) {
    let path = dir.join(name);
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    stream(command, file);
    let output = file_size_limit::capped(command, 0).output().unwrap();
    (output.status, fs::metadata(&path).unwrap().len())
}

#[test]
fn usage_and_setup_errors_still_exit_2_when_standard_error_hits_the_file_size_limit() {
    use std::os::unix::process::ExitStatusExt;
    let dir = scratch("capped-standard-error");
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", "echo line >&2"]).env_clear();
    let (premise, taken) = capped(&mut shell, &dir, "premise");
    assert_eq!(
        (premise.signal(), taken),
        (Some(libc::SIGXFSZ), 0),
        "the premise: under the cap, a write to a regular file ends a process that keeps the default action: {premise}"
    );
    let absent = dir.join("absent/mappings");
    let mut behind_the_word = Command::new(env!("CARGO_BIN_EXE_kestrike-soak"));
    behind_the_word.env_clear().args(["format-set", "check"]);
    let rows = usage_rows().into_iter().chain([
        ("acceptance-usage", acceptance_command("1", None)),
        ("acceptance-error", acceptance_command("1", Some(&absent))),
        ("a-word-behind-format-set", behind_the_word),
        (
            "soak-mappings",
            soak_command(Path::new("notes"), Path::new("receipt"), "1"),
        ),
        (
            "soak-error",
            soak_command(&absent, &dir.join("receipt"), "1"),
        ),
    ]);
    for (row, mut command) in rows {
        command.current_dir("/");
        let written = command.output().unwrap();
        let line = String::from_utf8_lossy(&written.stderr);
        assert_eq!(written.status.code(), Some(2), "{row}: {line}");
        assert!(
            line.starts_with("kestrike-soak: ") && line.ends_with('\n'),
            "{row}: the run reaches its line: {line:?}"
        );
        let (status, taken) = capped(&mut command, &dir, row);
        assert_eq!(status.code(), Some(2), "{row}: {status}");
        assert_eq!(taken, 0, "{row}: the capped file took no byte");
        let body = written.stderr.len() - 1;
        let part = dir.join(format!("{row}-part"));
        let errors = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)
            .unwrap();
        let partial = file_size_limit::capped(&mut command, body as u64)
            .stderr(errors)
            .output()
            .unwrap();
        assert_eq!(
            (partial.status.code(), fs::read(&part).unwrap()),
            (Some(2), written.stderr[..body].to_vec()),
            "{row}: under a cap one byte below its line the run writes the line without its newline and keeps its status"
        );
    }
    // The set of `format-set` on a standard output under the same cap: the word ends 2, the status of a set
    // that standard output did not take, and not by the limit's signal.
    let mut word = Command::new(env!("CARGO_BIN_EXE_kestrike-soak"));
    word.env_clear().arg("format-set").current_dir("/");
    let (status, taken) = capped_on(&mut word, &dir, "format-set", |command, set| {
        command.stdout(set);
    });
    assert_eq!(
        (status.code(), status.signal(), taken),
        (Some(2), None, 0),
        "the set of format-set on a standard output at the file size limit: {status}"
    );
}

#[test]
fn the_acceptance_mode_exits_2_on_a_usage_error_when_standard_error_refuses_writes() {
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let output = acceptance_command("2", None).stderr(full).output().unwrap();
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
}

const FILL: u8 = b'.';

/// `stalled` returns a pipe filled to its capacity with [`FILL`], so a write to the pipe waits until its read end
/// is read.
fn stalled() -> (std::io::PipeReader, std::io::PipeWriter) {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    let (reader, mut writer) = std::io::pipe().unwrap();
    // SAFETY: `writer` is a live pipe descriptor, and `F_GETPIPE_SZ` reads its capacity.
    let capacity = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETPIPE_SZ) };
    let capacity = usize::try_from(capacity).expect("the pipe states its capacity");
    writer.write_all(&vec![FILL; capacity]).unwrap();
    let mut full = libc::pollfd {
        fd: writer.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    // SAFETY: `full` is one initialized `pollfd`, which `poll` reads and writes.
    let ready = unsafe { libc::poll(&raw mut full, 1, 0) };
    assert_eq!(ready, 0, "the premise: the pipe is at its capacity");
    (reader, writer)
}

fn usage_rows() -> [(&'static str, Command); 4] {
    let mut soak = Command::new(env!("CARGO_BIN_EXE_kestrike-soak"));
    soak.env_clear();
    let mut misspelled = Command::new(env!("CARGO_BIN_EXE_kestrike-soak"));
    misspelled.env_clear().env("KESTRIKE_SOAK_SECOND", "1");
    let mut beside = acceptance_command("1", None);
    beside.env("KESTRIKE_SOAK_SEED", "1");
    [
        ("acceptance", acceptance_command("2", None)),
        ("soak", soak),
        ("misspelled", misspelled),
        ("beside", beside),
    ]
}

#[test]
fn a_standard_stream_whose_reader_has_stopped_leaves_each_run_its_exit_status_at_the_write_s_bound()
{
    use std::io::Read;
    use std::process::Stdio;
    use std::time::{Duration, Instant};
    let bound = kestrike::soak::SMOKE.patience;
    let margin = Duration::from_secs(5);
    let mut help = Command::new(env!("CARGO_BIN_EXE_kestrike-soak"));
    help.env_clear().arg("--help");
    let usage = usage_rows().map(|(row, command)| (row, command, 2));
    struct Held {
        row: &'static str,
        expected: i32,
        reader: std::io::PipeReader,
        child: std::process::Child,
        started: Instant,
        ended: Option<std::process::ExitStatus>,
        running: Duration,
    }
    let mut held: Vec<_> = (usage.into_iter())
        .chain([("help", help, 3)])
        .map(|(row, mut command, expected)| {
            let (reader, writer) = stalled();
            let started = Instant::now();
            // The help text goes to standard output, and the line of every other row to standard error.
            let (output, error) = match row {
                "help" => (Stdio::from(writer), Stdio::null()),
                _ => (Stdio::null(), Stdio::from(writer)),
            };
            let child = command
                .current_dir("/")
                .stdout(output)
                .stderr(error)
                .spawn()
                .unwrap();
            Held {
                row,
                expected,
                reader,
                child,
                started,
                ended: None,
                running: Duration::ZERO,
            }
        })
        .collect();
    while held.iter().any(|run| run.ended.is_none()) {
        std::thread::sleep(Duration::from_millis(50));
        let mut overdue = false;
        for run in held.iter_mut().filter(|run| run.ended.is_none()) {
            let seen = run.started.elapsed();
            run.ended = run.child.try_wait().unwrap();
            if run.ended.is_none() {
                run.running = seen;
                overdue |= seen > bound + Duration::from_secs(15);
            }
        }
        if overdue {
            let mut inside = Vec::new();
            for run in held.iter_mut().filter(|run| run.ended.is_none()) {
                run.child.kill().unwrap();
                run.child.wait().unwrap();
                inside.push(format!("{} {:?} behind its start", run.row, run.running));
            }
            panic!("still inside its final write: {inside:?}");
        }
    }
    for run in held {
        let Held {
            row,
            expected,
            mut reader,
            ended,
            running,
            ..
        } = run;
        let status = ended.expect("each run ended");
        assert_eq!(status.code(), Some(expected), "{row}: {status}");
        assert!(
            running + margin >= bound,
            "{row}: the premise: the run was last seen running {running:?} behind its start"
        );
        let mut left = Vec::new();
        reader.read_to_end(&mut left).unwrap();
        assert!(
            left.iter().all(|&byte| byte == FILL),
            "{row}: the pipe holds its fill alone: {:?}",
            String::from_utf8_lossy(&left).trim_start_matches(char::from(FILL))
        );
    }
}

fn ignores_sigxfsz(status: &str) -> bool {
    let status = fs::read_to_string(status).unwrap_or_default();
    status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .is_some_and(|set| {
            u64::from_str_radix(set.trim(), 16).unwrap() & (1 << (libc::SIGXFSZ - 1)) != 0
        })
}

#[test]
fn each_run_ignores_sigxfsz_ahead_of_its_final_line() {
    use std::os::unix::process::CommandExt;
    use std::time::{Duration, Instant};
    fn default_sigxfsz() -> std::io::Result<()> {
        // SAFETY: `SIG_DFL` selects the operating system's default action for `SIGXFSZ`.
        if unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL) } == libc::SIG_ERR {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
    for (row, mut command) in usage_rows() {
        let (reader, writer) = stalled();
        // SAFETY: `default_sigxfsz` runs in the forked child ahead of the exec and makes one `signal` call on its
        // own stack.
        unsafe { command.pre_exec(default_sigxfsz) };
        let mut child = command
            .current_dir("/")
            .stdout(std::process::Stdio::null())
            .stderr(writer)
            .spawn()
            .unwrap();
        let status = format!("/proc/{}/status", child.id());
        let looking = Instant::now();
        while !ignores_sigxfsz(&status) && looking.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let ignored = ignores_sigxfsz(&status);
        let running = child.try_wait().unwrap().is_none();
        child.kill().unwrap();
        child.wait().unwrap();
        drop(reader);
        assert!(
            running,
            "{row}: the premise: the run waits inside its final line"
        );
        assert!(
            ignored,
            "{row}: the run ignores SIGXFSZ inside its final line"
        );
    }
}

#[test]
fn the_soak_run_exits_2_on_its_usage_mappings_and_error_lines_when_standard_error_refuses_writes() {
    use std::io::Write;
    let [_, (_, usage), (_, misspelled), (_, beside)] = usage_rows();
    let mappings = soak_command(Path::new("notes"), Path::new("receipt"), "1");
    let mut error = soak_command(Path::new("mappings"), Path::new("receipt"), "1");
    error.env_remove("KESTRIKE_N_REG");
    let lines = [
        (
            usage,
            concat!(
                "kestrike-soak: usage: KESTRIKE_MAPPINGS=<state dir>/mappings KESTRIKE_SOAK_RECEIPT=<path> ",
                "KESTRIKE_N_REG=<registrants, 1 to 4094> KESTRIKE_N_RESV=2 KESTRIKE_T_REPORT=<microseconds, 1 or more> ",
                "KESTRIKE_T_PA=<microseconds, 1 or more> KESTRIKE_N_RETRY=<count, 1 to 4294967295> ",
                "KESTRIKE_SERVING_WINDOW_US=<microseconds above max(KESTRIKE_REPORT_PERIOD_US, KESTRIKE_T_REPORT) + KESTRIKE_T_REPORT + ",
                "KESTRIKE_CLOCK_ERROR_US> KESTRIKE_REPORT_PERIOD_US=<microseconds, 1 or more> ",
                "KESTRIKE_CLOCK_ERROR_US=<microseconds, 0 or more> [KESTRIKE_SOAK_SECONDS=<seconds, 1 or more; 60>] ",
                "[KESTRIKE_SOAK_SEED=<number; 1>] [KESTRIKE_ALLOW_NO_IOMMU=1] kestrike-soak, or ",
                "KESTRIKE_DEVICE_ACCEPTANCE=1 KESTRIKE_MAPPINGS=<state dir>/mappings [KESTRIKE_ALLOW_NO_IOMMU=1] ",
                "kestrike-soak\n"
            ),
        ),
        (
            mappings,
            "kestrike-soak: KESTRIKE_MAPPINGS names the state directory's `mappings` file\n",
        ),
        (
            error,
            "kestrike-soak: reservation inputs: missing KESTRIKE_N_REG\n",
        ),
        (
            misspelled,
            "kestrike-soak: KESTRIKE_SOAK_SECOND is set and is no input of this command; the nearest input by spelling is KESTRIKE_SOAK_SECONDS\n",
        ),
        (
            beside,
            "kestrike-soak: KESTRIKE_DEVICE_ACCEPTANCE is set beside KESTRIKE_SOAK_SEED, an input of the soak run; the device acceptance mode takes KESTRIKE_MAPPINGS and KESTRIKE_ALLOW_NO_IOMMU alone, so unset KESTRIKE_DEVICE_ACCEPTANCE for a soak run or the soak run's inputs for the device acceptance mode\n",
        ),
    ];
    let expected = lines
        .each_ref()
        .map(|&(_, line)| (line, [(Some(2), vec![]), (Some(2), vec![])]));
    let ends: Vec<_> = lines
        .into_iter()
        .map(|(mut command, line)| {
            command.current_dir("/");
            let written = command.output().unwrap();
            assert_eq!(
                (
                    written.status.code(),
                    String::from_utf8_lossy(&written.stderr)
                ),
                (Some(2), line.into()),
                "the child reaches its line"
            );
            let mut full = fs::OpenOptions::new()
                .write(true)
                .open("/dev/full")
                .unwrap();
            assert_eq!(
                full.write(b"x").unwrap_err().raw_os_error(),
                Some(libc::ENOSPC),
                "the child's standard error refuses writes"
            );
            let filled = command.stderr(full).output().unwrap();
            let (reader, mut gone) = std::io::pipe().unwrap();
            drop(reader);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let refusal = loop {
                match gone.write(b"x") {
                    Err(refusal) => break refusal,
                    Ok(_) => assert!(
                        std::time::Instant::now() < deadline,
                        "the pipe's read end stayed open for ten seconds"
                    ),
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            };
            assert_eq!(
                refusal.raw_os_error(),
                Some(libc::EPIPE),
                "the child's standard error is a pipe whose reader has gone"
            );
            let broken = command.stderr(gone).output().unwrap();
            (
                line,
                [filled, broken].map(|output| (output.status.code(), output.stdout)),
            )
        })
        .collect();
    assert_eq!(ends, expected);
}

fn entries(dir: &Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

#[test]
fn the_acceptance_mode_refuses_another_selector_value_and_a_missing_mappings_path_with_its_usage_line()
 {
    let dir = scratch("acceptance-usage");
    fs::write(dir.join("mappings"), b"the binding record").unwrap();
    fs::write(dir.join("notes"), b"a sibling file").unwrap();
    let before = entries(&dir);
    let mappings = dir.join("mappings");
    let notes = dir.join("notes");
    let slashed = dir.join("mappings/");
    let dotted = dir.join("mappings/.");
    for (selector, path) in [
        ("1", Some(slashed.as_path())),
        ("1", Some(dotted.as_path())),
        ("0", Some(mappings.as_path())),
        ("", Some(mappings.as_path())),
        ("yes", Some(mappings.as_path())),
        ("1 ", Some(mappings.as_path())),
        ("1", None),
        ("1", Some(notes.as_path())),
    ] {
        let output = acceptance(selector, path);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{selector:?} {path:?}: {stderr}"
        );
        assert_eq!(stderr, ACCEPTANCE_USAGE, "{selector:?} {path:?}");
        assert!(output.stdout.is_empty(), "{selector:?} {path:?}");
        assert_eq!(
            entries(&dir),
            before,
            "{selector:?} {path:?}: the run created no file"
        );
    }
}

#[test]
fn the_acceptance_mode_refuses_a_held_lock_a_refused_state_directory_and_a_file_that_is_no_mappings_record_with_the_soak_s_text()
 {
    use std::os::unix::fs::PermissionsExt;
    for case in ["held-lock", "open-directory", "open-held", "no-record"] {
        let dir = scratch(&format!("acceptance-{case}"));
        let mappings = dir.join("mappings");
        fs::write(&mappings, b"not a mappings record").unwrap();
        let held = matches!(case, "held-lock" | "open-held").then(|| {
            let lock = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(dir.join("bind.lock"))
                .unwrap();
            lock.try_lock().unwrap();
            lock
        });
        if matches!(case, "open-directory" | "open-held") {
            fs::set_permissions(&*dir, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let output = acceptance("1", Some(&mappings));
        let after = entries(&dir);
        let soak = soak(&mappings, &dir.join("receipt"), "1");
        fs::set_permissions(&*dir, fs::Permissions::from_mode(0o700)).unwrap();
        drop(held);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let expected = match case {
            "held-lock" => "kestrike-soak: owner lock: ",
            "open-directory" | "open-held" => "kestrike-soak: state directory: ",
            _ => "kestrike-soak: mappings: ",
        };
        assert_eq!(output.status.code(), Some(2), "{case}: {stderr}");
        assert!(stderr.starts_with(expected), "{case}: {stderr}");
        let soak_stderr = String::from_utf8_lossy(&soak.stderr);
        let refusal = match case {
            "no-record" => after_inputs(&soak_stderr),
            _ => &soak_stderr,
        };
        assert_eq!(stderr, refusal, "{case}");
        assert!(output.stdout.is_empty(), "{case}");
        let kept: &[&str] = match case {
            "open-directory" => &["mappings"],
            _ => &["bind.lock", "mappings"],
        };
        assert_eq!(
            after, kept,
            "{case}: no receipt, no soak store, and the lock file the rule's directory or the test's held lock left"
        );
    }
}

#[test]
fn a_bare_mappings_name_locks_the_working_directory_in_both_runs() {
    for mode in ["soak", "acceptance"] {
        let dir = scratch(&format!("bare-{mode}"));
        fs::write(dir.join("mappings"), b"not a mappings record").unwrap();
        let mut command = match mode {
            "soak" => soak_command(Path::new("mappings"), &dir.join("receipt"), "1"),
            _ => acceptance_command("1", Some(Path::new("mappings"))),
        };
        let output = command.current_dir(&*dir).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{mode}: {stderr}");
        let refusal = match mode {
            "soak" => after_inputs(&stderr),
            _ => &stderr,
        };
        assert!(
            refusal.starts_with("kestrike-soak: mappings: "),
            "{mode}: the run took the lock and went on to the record: {stderr}"
        );
        assert!(output.stdout.is_empty(), "{mode}");
        assert!(
            entries(&dir).contains(&"bind.lock".into()),
            "{mode}: the lock file stands in the working directory"
        );
    }
}

#[test]
fn a_missing_state_directory_refuses_both_runs_at_the_owner_lock() {
    let dir = scratch("missing-state");
    let mappings = dir.join("absent/mappings");
    let expected = "kestrike-soak: owner lock: No such file or directory (os error 2)";
    for output in [
        soak(&mappings, &dir.join("receipt"), "1"),
        acceptance("1", Some(&mappings)),
    ] {
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(stderr.lines().next(), Some(expected), "{stderr}");
        assert!(output.stdout.is_empty(), "{output:?}");
    }
    assert!(entries(&dir).is_empty(), "a refused run created a file");
}

const BIND_FIRST: &str = "kestrike-soak: remedy: give KESTRIKE_MAPPINGS the mappings path of the state directory that the bind of this volume was made with, the bind's --state-dir; where no bind was made with it, make the bind first: see RB-bind-volume step 1\n";

#[test]
fn a_missing_state_directory_names_the_directory_and_the_bind_s_state_directory_as_the_act() {
    let dir = scratch("missing-state-cause");
    let absent = dir.join("absent");
    let mappings = absent.join("mappings");
    let expected = format!(
        "kestrike-soak: owner lock: No such file or directory (os error 2)\n\
         kestrike-soak: cause: no directory stands at {}, the state directory that KESTRIKE_MAPPINGS names\n\
         {BIND_FIRST}",
        absent.display()
    );
    for output in [
        soak(&mappings, &dir.join("receipt"), "1"),
        acceptance("1", Some(&mappings)),
    ] {
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), expected);
    }
    assert!(entries(&dir).is_empty(), "a refused run created a file");
}

#[test]
fn a_state_directory_with_no_record_names_the_directory_and_the_bind_s_state_directory_as_the_act()
{
    let dir = scratch("no-record-cause");
    let state = fs::canonicalize(&*dir).unwrap();
    let mappings = dir.join("mappings");
    let expected = format!(
        "kestrike-soak: mappings: Io(Os {{ code: 2, kind: NotFound, message: \"No such file or directory\" }})\n\
         kestrike-soak: cause: the state directory {} holds no record named mappings\n\
         {BIND_FIRST}",
        state.display()
    );
    let run = soak(&mappings, &dir.join("receipt"), "1");
    assert_eq!(run.status.code(), Some(2), "{run:?}");
    assert_eq!(
        after_inputs(&String::from_utf8_lossy(&run.stderr)),
        expected
    );
    let accepted = acceptance("1", Some(&mappings));
    assert_eq!(accepted.status.code(), Some(2), "{accepted:?}");
    assert_eq!(String::from_utf8_lossy(&accepted.stderr), expected);
    assert_eq!(
        entries(&dir),
        ["bind.lock", "receipt"],
        "a refused run made the lock file and the receipt its open created"
    );
    assert_eq!(fs::read(dir.join("receipt")).unwrap(), b"");
}

#[test]
fn a_refusal_of_another_kind_than_a_missing_entry_keeps_its_one_line() {
    let dir = scratch("other-kind");
    fs::write(dir.join("notes"), b"").unwrap();
    let through = dir.join("notes/state/mappings");
    let through_a_file = format!(
        "kestrike-soak: state directory: {:?}: Not a directory (os error 20)\n",
        dir.join("notes/state")
    );
    for output in [
        soak(&through, &dir.join("receipt"), "1"),
        acceptance("1", Some(&through)),
    ] {
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), through_a_file);
    }
    let state = scratch("other-kind-record");
    let mappings = state.join("mappings");
    fs::create_dir(&mappings).unwrap();
    let run = soak(&mappings, &dir.join("receipt"), "1");
    let accepted = acceptance("1", Some(&mappings));
    for (output, stderr) in [
        (
            &run,
            after_inputs(&String::from_utf8_lossy(&run.stderr)).to_owned(),
        ),
        (
            &accepted,
            String::from_utf8_lossy(&accepted.stderr).into_owned(),
        ),
    ] {
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert!(stderr.starts_with("kestrike-soak: mappings: "), "{stderr}");
        assert!(!stderr.contains("NotFound"), "{stderr}");
    }
}

#[test]
fn a_record_of_another_format_names_its_format_this_build_s_and_the_build_that_wrote_it() {
    for (name, first, stated) in [
        ("below", "format=3\n", Some(3)),
        ("above", "format=6\n", Some(6)),
        ("unstated", "", None),
        ("zero", "format=0\n", None),
        ("second-line", "boot=b\nformat=3\n", Some(3)),
    ] {
        let dir = scratch(&format!("other-format-{name}"));
        let mappings = dir.join("mappings");
        let text = format!("{first}instance=i-0\n");
        fs::write(&mappings, &text).unwrap();
        let expected = match stated {
            Some(format) => other_format_refusal(&dir, format),
            None => "kestrike-soak: mappings: Version\n".to_owned(),
        };
        let run = soak(&mappings, &dir.join("receipt"), "1");
        assert_eq!(run.status.code(), Some(2), "{name}: {run:?}");
        assert_eq!(
            after_inputs(&String::from_utf8_lossy(&run.stderr)),
            expected,
            "{name}"
        );
        let accepted = acceptance("1", Some(&mappings));
        assert_eq!(accepted.status.code(), Some(2), "{name}: {accepted:?}");
        assert_eq!(
            String::from_utf8_lossy(&accepted.stderr),
            expected,
            "{name}"
        );
        assert_eq!(fs::read_to_string(&mappings).unwrap(), text, "{name}");
    }
    let own = Command::new(env!("CARGO_BIN_EXE_kestrike-soak"))
        .env_clear()
        .arg("--version")
        .output()
        .unwrap();
    let own = String::from_utf8_lossy(&own.stdout);
    assert!(
        own.lines().any(|line| line == "family=Mappings reads=4-5"),
        "this build's own answer names the format the remedy states: {own}"
    );
}

#[test]
fn a_record_of_an_earlier_boot_of_this_instance_ends_the_run_with_status_2_and_names_the_release() {
    use kestrike::bind::{DeviceKind, Host, Mappings, NvmeBinding, WcManifest, WcModule};
    let Some((instance, boot)) = Host::system().shown_instance_and_boot() else {
        let reason = "this host shows no instance ID and boot ID";
        assert!(
            std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
            "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
        );
        eprintln!("not run: {reason}");
        return;
    };
    let earlier = match boot.as_str() {
        "6f2a9a1c-0000-4000-8000-000000000001" => "6f2a9a1c-0000-4000-8000-000000000002",
        _ => "6f2a9a1c-0000-4000-8000-000000000001",
    };
    let record = |instance: String| Mappings {
        instance,
        boot: earlier.to_owned(),
        wc: WcManifest {
            kernel: "6.1.0-wc".into(),
            config_sha256: "aa".repeat(32),
            patch: "wc-1".into(),
            modules: vec![WcModule {
                name: "vfio_pci".into(),
                file: "/lib/modules/6.1.0-wc/extra/vfio-pci.ko".into(),
                sha256: "bb".repeat(32),
                srcversion: "4C1D2E3F4A5B6C7D8E9F0A1".into(),
            }],
        },
        nvme: Some(NvmeBinding {
            volume: "vol-0123456789abcdef0".into(),
            bdf: "0000:00:1f.0".into(),
            nsid: 1,
            sector_size: 512,
            capacity: 64 << 30,
            original_driver: "nvme".into(),
            original_override: None,
            kind: DeviceKind::Ebs,
            serial: "vol0123456789abcdef0".into(),
            pci: (0x1d0f, 0x8061),
        }),
        eni: None,
        marks: kestrike::bind::Marks::default(),
    };
    for (case, instance) in [
        ("boot", instance.clone()),
        ("instance", format!("{instance}1")),
    ] {
        let dir = scratch(&format!("earlier-{case}"));
        let mappings = dir.join("mappings");
        record(instance).write(&mappings).unwrap();
        let bytes = fs::read(&mappings).unwrap();
        let output = soak(&mappings, &dir.join("receipt"), "1");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{case}: {stderr}");
        let printed: Vec<&str> = after_inputs(&stderr).lines().collect();
        if case == "boot" {
            let state = fs::canonicalize(&*dir).unwrap();
            let state = state.to_str().expect("premise: a scratch path of UTF-8");
            let bare = |byte: u8| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte);
            assert!(
                state.bytes().all(bare),
                "premise: the scratch path {state:?} holds letters, digits and /._- alone"
            );
            assert_eq!(printed.len(), 2, "{stderr}");
            assert_eq!(printed[0], "kestrike-soak: mappings: Boot");
            let opening =
                "kestrike-soak: remedy: the record is of an earlier boot of this instance; ";
            assert!(printed[1].starts_with(opening), "{stderr}");
            let hold = "keep every other bind, release and client start off the directory until the \
                        release has returned";
            assert!(printed[1].contains(hold), "{stderr}");
            let barred = "where a hosted client ran on this boot, as the entry conditions of \
                          RB-bind-volume state, where a bind or a release has run there since this \
                          soak run started, or where that hold cannot be kept, release nothing and \
                          escalate with this output to the owner of the host's bindings";
            assert!(printed[1].contains(barred), "{stderr}");
            assert!(
                !printed[1].contains("this line"),
                "the run read the record ahead of its line, so no span of the remedy starts at the line: {stderr}"
            );
            let release = format!(": kestrike-bind --release --state-dir {state}");
            assert!(printed[1].ends_with(&release), "{stderr}");
        } else {
            let record = fs::canonicalize(&*dir).unwrap().join("mappings");
            let record = record.display();
            let expected = [
                "kestrike-soak: mappings: Instance".to_owned(),
                format!(
                    "kestrike-soak: cause: the record {record} holds another instance ID than \
                     /sys/devices/virtual/dmi/id/board_asset_tag reads on this host, as a record \
                     written on another instance does"
                ),
                format!(
                    "kestrike-soak: remedy: where the binding meant belongs to another directory, \
                     give KESTRIKE_MAPPINGS the mappings path of that one; otherwise escalate with \
                     this output to the owner of the host's bindings, and leave the record {record} \
                     in place"
                ),
            ];
            assert_eq!(printed, expected);
        }
        assert_eq!(fs::read(&mappings).unwrap(), bytes, "{case}");
        assert!(
            !dir.join("soak-store").exists(),
            "{case}: the refusal stands ahead of the soak store"
        );
        let text = String::from_utf8(bytes).unwrap();
        let rest = text
            .strip_prefix("format=4\n")
            .expect("the writer's format line");
        fs::write(&mappings, format!("format=5\n{rest}nvme.mark=4711\n")).unwrap();
        let marked = soak(&mappings, &dir.join("receipt"), "1");
        assert_eq!(
            (
                marked.status.code(),
                after_inputs(&String::from_utf8_lossy(&marked.stderr))
            ),
            (Some(2), after_inputs(&stderr)),
            "{case}: the same record in format 5"
        );
        fs::write(&mappings, format!("format=5\n{rest}")).unwrap();
        let unmarked = soak(&mappings, &dir.join("receipt"), "1");
        assert_eq!(unmarked.status.code(), Some(2), "{case}: {unmarked:?}");
        assert_eq!(
            after_inputs(&String::from_utf8_lossy(&unmarked.stderr)),
            "kestrike-soak: mappings: Format(\"nvme.mark\")\n",
            "{case}: format 5 without the controller's mark"
        );
    }
}

const HELP: &str = include_str!("../help/kestrike-soak.txt");

/// The first line of `clock-reading` holds the six settings of the soak's reader under the names of the probe's
/// words, and the probe takes them: `kestrike-inspect clock-probe`, given each member as the word of its name,
/// prints the same six members behind its own first word. The case rejects a first line that spells a member
/// otherwise than the probe's word, as `read_attempts` does, one that prints the scale under another name than the
/// probe's word for it, one that prints a path outside quotes and one that leaves a setting out.
///
/// Behind the six the line names the two files the word's reader holds open, by the device number and the
/// inode number of each, or by the word `unopened`. The case opens the two default paths itself, as the reader
/// admits them, a regular file at the segment's path and a regular file or a character device at the marker's,
/// and holds the line to what its own files give; the probe's first line ends with the same members.
///
/// The second line holds the reading's members in their order, each under its own name: the width stands
/// behind the later bound as `width_ns`, and on AArch64 the line ends with the reader's word of its writer.
#[test]
fn the_clock_reading_word_prints_the_settings_a_probe_takes_and_one_reading_and_leaves_the_state_directory_unchanged()
 {
    let dir = scratch("clock-reading");
    fs::write(dir.join("mappings"), b"not a mappings record").unwrap();
    let before = entries(&dir);
    let output = Command::new(env!("CARGO_BIN_EXE_kestrike-soak"))
        .env_clear()
        .arg("clock-reading")
        .current_dir(&*dir)
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    let code = output.status.code();
    assert!(
        code == Some(0) || code == Some(1),
        "exit {code:?}\n{stderr}{stdout}"
    );
    assert!(stderr.is_empty(), "{stderr}");
    let (settings, line) = stdout
        .strip_suffix('\n')
        .and_then(|lines| lines.split_once('\n'))
        .unwrap_or_else(|| panic!("the word prints two lines, each with its newline: {stdout:?}"));
    assert!(!line.contains('\n'), "{stdout:?}");
    // The soak's reader: the target's default segment and the marker device, smeared UTC, four read attempts, a
    // suspend bracket of one millisecond and a contract of ten.
    let segment = if cfg!(target_arch = "aarch64") {
        "/run/kestrike-clock/shm0"
    } else {
        "/var/run/clockbound/shm0"
    };
    let members = format!(
        "segment=\"{segment}\" marker=\"/dev/vmclock0\" scale=utc-smeared read-attempts=4 bracket-limit-ns=1000000 max-uncertainty-ns=10000000"
    );
    let held = |name: &str, path: &str, device: bool| {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        let meta = fs::File::open(path)
            .and_then(|file| file.metadata())
            .ok()
            .filter(|meta| {
                meta.file_type().is_file() || (device && meta.file_type().is_char_device())
            });
        match meta {
            Some(meta) if meta.file_type().is_char_device() => format!(
                "{name}-dev={} {name}-ino={} {name}-rdev={}",
                meta.dev(),
                meta.ino(),
                meta.rdev()
            ),
            Some(meta) => format!("{name}-dev={} {name}-ino={}", meta.dev(), meta.ino()),
            None => format!("{name}-dev=unopened {name}-ino=unopened"),
        }
    };
    let files = format!(
        "{} {}",
        held("segment", segment, false),
        held("marker", "/dev/vmclock0", true)
    );
    assert_eq!(settings, format!("clock-reading {members} {files}"));
    // One reading of a probe that is given each member as the word of its name. The probe opens the two paths
    // for reading and writes no file.
    let mut probe = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
    probe.env_clear().arg("clock-probe");
    for member in members.split(' ') {
        let (name, value) = member.split_once('=').unwrap();
        probe.arg(format!("--{name}")).arg(value.trim_matches('"'));
    }
    let probed = probe.args(["--wait-ms", "0"]).output().unwrap();
    let report = String::from_utf8_lossy(&probed.stdout);
    assert!(
        report.starts_with(&format!("clock-probe {members} wait-ms=0 ")),
        "{probed:?}"
    );
    let first = report.lines().next().unwrap_or_default();
    let held = first
        .split_once(" inputs=")
        .and_then(|(_, behind)| behind.split_once(' '))
        .map(|(_, held)| held);
    assert!(
        held.is_some_and(|held| held.starts_with(&files)),
        "{probed:?}"
    );
    let names: Vec<&str> = line
        .split_whitespace()
        .map(|field| field.split_once('=').map_or(field, |(name, _)| name))
        .collect();
    let mut expected = vec!["trust", "reason"];
    match code {
        Some(0) => assert!(line.contains("reason=none"), "{line}"),
        Some(1) => expected.push("sub_reason"),
        _ => unreachable!(),
    }
    expected.extend([
        "earliest",
        "latest",
        "width_ns",
        "max_uncertainty_ns",
        "sample",
        "digest",
    ]);
    if cfg!(target_arch = "aarch64") {
        expected.push("writer");
    }
    assert_eq!(names, expected, "{line}");
    assert_eq!(entries(&dir), before);
}

/// When `printed` returns `Unjudged::Undelivered`, `kestrike-soak` reports the write error on standard error and exits with status 3.
#[test]
fn a_clock_reading_whose_line_standard_output_refuses_exits_3_and_names_the_refusal() {
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrike-soak"))
        .env_clear()
        .arg("clock-reading")
        .stdout(full)
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(3), "{stderr}");
    assert!(
        stderr.starts_with("kestrike-soak: standard output:"),
        "{stderr:?}"
    );
}

fn refused_word(quoted: &str) -> String {
    format!(
        "kestrike-soak: the command line holds {quoted}, and it takes --help, -h or format-set alone, or --version or -V, or clock-reading alone; the program reads its inputs from the environment, which kestrike-soak --help lists\n"
    )
}

/// The set the soak executable under test owes for `format-set`: the form line and the digest line with the
/// SHA-256 of that executable's bytes, computed here, ahead of the 25 rows of the set this build declares, in
/// the set's order.
fn declared_set() -> String {
    use sha2::{Digest, Sha256};
    let digest: String = Sha256::digest(fs::read(env!("CARGO_BIN_EXE_kestrike-soak")).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!(
        "format-set=1\nexecutable-sha256={digest}\n{}",
        format_set_word::declared_rows()
    )
}

/// What a word row of the command line owes: the help text, the declared set, or the refusal that quotes a
/// word.
#[derive(Clone, Copy)]
enum Answer {
    Help,
    FormatSet,
    Refused(&'static str),
}

fn mode_command(mode: &str, mappings: &Path, receipt: &Path) -> Command {
    match mode {
        "soak" => soak_command(mappings, receipt, "1"),
        _ => acceptance_command("1", Some(mappings)),
    }
}

/// A word of the command line is answered ahead of both modes, with the variables of either mode set: `--help`
/// and `-h` print the help text, `format-set` prints the declared set, and every other word and each second
/// word is refused by the one line that quotes the first word the program refuses, except `--version` and
/// `-V`, which answer the version at any place among the words, behind `format-set` as well. No row changes
/// the standing receipt, the mappings file or the state directory, which holds no owner lock behind it; with
/// no word the same variables take that lock. The set of `format-set` is the text the same executable prints
/// under an empty environment, so no variable of either mode changes what the word prints. The refused rows
/// around the word hold a word behind it, the word behind `--help` and `-h`, its spelling in another case,
/// behind two dashes and one letter short, the word with a byte that is no UTF-8, and the word `build`, which
/// the program does not take.
#[test]
fn a_word_of_the_command_line_ends_both_modes_ahead_of_the_mappings_the_receipt_and_the_owner_lock()
{
    use Answer::{FormatSet, Help, Refused};
    use std::os::unix::ffi::OsStrExt;
    const STANDING: &[u8] = b"{\"line\": \"an earlier run's evidence\"}\n";
    const RECORD: &[u8] = b"not a mappings record";
    let set = declared_set();
    let bare = Command::new(env!("CARGO_BIN_EXE_kestrike-soak"))
        .env_clear()
        .arg("format-set")
        .output()
        .unwrap();
    assert_eq!(
        (bare.status.code(), String::from_utf8_lossy(&bare.stdout)),
        (Some(0), set.as_str().into()),
        "the premise: under an empty environment the executable prints its own digest and the declared rows"
    );
    let rows: [(&[&[u8]], Answer); 23] = [
        (&[b"--help"], Help),
        (&[b"-h"], Help),
        (&[b"format-set"], FormatSet),
        (&[b"version"], Refused("\"version\"")),
        (&[b"--dry-run"], Refused("\"--dry-run\"")),
        (&[b"check"], Refused("\"check\"")),
        (&[b"--frobnicate"], Refused("\"--frobnicate\"")),
        (&[b"--help", b"check"], Refused("\"check\"")),
        (&[b"-h", b"-v"], Refused("\"-v\"")),
        (&[b"check", b"--help"], Refused("\"check\"")),
        (&[b"a\nb"], Refused("\"a\\nb\"")),
        (&[b"\xffcheck"], Refused("\"\u{fffd}check\"")),
        (&[b"format-set", b"format-set"], Refused("\"format-set\"")),
        (&[b"format-set", b"check"], Refused("\"check\"")),
        (&[b"format-set", b"--help"], Refused("\"--help\"")),
        (&[b"format-set", b"\xffcheck"], Refused("\"\u{fffd}check\"")),
        (&[b"--help", b"format-set"], Refused("\"format-set\"")),
        (&[b"-h", b"format-set"], Refused("\"format-set\"")),
        (&[b"Format-Set"], Refused("\"Format-Set\"")),
        (&[b"--format-set"], Refused("\"--format-set\"")),
        (&[b"format-se"], Refused("\"format-se\"")),
        (&[b"format-set\xff"], Refused("\"format-set\u{fffd}\"")),
        (&[b"build"], Refused("\"build\"")),
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for mode in ["soak", "acceptance"] {
        let dir = scratch(&format!("words-{mode}"));
        let (record, receipt) = (dir.join("mappings"), dir.join("receipt"));
        fs::write(&record, RECORD).unwrap();
        fs::write(&receipt, STANDING).unwrap();
        let stand = entries(&dir);
        for (words, answer) in rows {
            let output = mode_command(mode, &record, &receipt)
                .args(words.iter().map(|word| std::ffi::OsStr::from_bytes(word)))
                .output()
                .unwrap();
            seen.push((
                (mode, words),
                output.status.code(),
                String::from_utf8_lossy(&output.stdout).into_owned(),
                String::from_utf8(output.stderr).unwrap(),
                (fs::read(&receipt).unwrap(), fs::read(&record).unwrap()),
                entries(&dir),
            ));
            let (status, printed, line) = match answer {
                Help => (0, HELP.to_owned(), String::new()),
                FormatSet => (0, set.clone(), String::new()),
                Refused(quoted) => (2, String::new(), refused_word(quoted)),
            };
            expected.push((
                (mode, words),
                Some(status),
                printed,
                line,
                (STANDING.to_vec(), RECORD.to_vec()),
                stand.clone(),
            ));
        }
        for asked in ["--version", "-V"] {
            let lines: [&[&str]; 6] = [
                &[asked],
                &["version", asked],
                &[asked, "--bogus"],
                &["--help", asked],
                &[asked, "-h"],
                &["format-set", asked],
            ];
            for words in lines {
                let output = mode_command(mode, &record, &receipt)
                    .args(words)
                    .output()
                    .unwrap();
                version::assert_answer("kestrike-soak", &formats(), &output, &(mode, words));
                assert_eq!(
                    (
                        fs::read(&receipt).unwrap(),
                        fs::read(&record).unwrap(),
                        entries(&dir)
                    ),
                    (STANDING.to_vec(), RECORD.to_vec(), stand.clone()),
                    "{mode} {words:?}: the standing receipt's bytes, the mappings file's bytes and the \
                     state directory's entries"
                );
            }
        }
        let wordless = mode_command(mode, &record, &receipt).output().unwrap();
        assert_eq!(
            (
                wordless.status.code(),
                entries(&dir).contains(&"bind.lock".into())
            ),
            (Some(2), true),
            "{mode}: the premise: with no word, the same variables take the owner lock: {wordless:?}"
        );
    }
    assert_eq!(
        seen, expected,
        "((the mode and the words), the exit status, standard output, standard error, (the standing receipt's \
         bytes, the mappings file's bytes), the state directory's entries)"
    );
    let table = status_rows(HELP);
    for (status, phrase) in [
        (
            0,
            "For --version or -V, the answer of a build that recorded a revision stands on standard output.",
        ),
        (
            1,
            "For --version or -V, the build recorded no revision or standard output refused the answer.",
        ),
    ] {
        let stated = &table.iter().find(|&&(row, _)| row == status).unwrap().1;
        assert!(
            stated.contains(phrase),
            "the row of {status} holds {phrase:?}: {stated}"
        );
    }
}

#[test]
fn the_command_line_is_read_ahead_of_a_misspelled_name_and_of_the_selector_beside_a_soak_input() {
    let word = refused_word("\"check\"");
    for (row, mut command) in usage_rows() {
        let answer = command.args(["--help", "-V"]).output().unwrap();
        version::assert_answer("kestrike-soak", &formats(), &answer, &row);
    }
    for (row, mut command) in usage_rows() {
        let help = command.arg("--help").output().unwrap();
        assert_eq!(
            (help.status.code(), String::from_utf8_lossy(&help.stdout)),
            (Some(0), HELP.into()),
            "{row}"
        );
        assert!(help.stderr.is_empty(), "{row}");
        let refused = command.arg("check").output().unwrap();
        assert_eq!(
            (
                refused.status.code(),
                String::from_utf8_lossy(&refused.stderr)
            ),
            (Some(2), word.as_str().into()),
            "{row}"
        );
    }
    // The word `format-set` is read ahead of the same names: under each row's environment the program prints
    // its set, the SHA-256 of its own file ahead of the declared rows, with nothing on standard error.
    let set = declared_set();
    for (row, mut command) in usage_rows() {
        let printed = command.arg("format-set").output().unwrap();
        assert_eq!(
            (
                printed.status.code(),
                String::from_utf8_lossy(&printed.stdout),
                String::from_utf8_lossy(&printed.stderr)
            ),
            (Some(0), set.as_str().into(), "".into()),
            "{row}: format-set is read ahead of the row's names"
        );
    }
}

/// `status_rows` joins continuation lines to the preceding exit-status text with a single space.
fn status_rows(help: &str) -> Vec<(i32, String)> {
    let mut rows: Vec<(i32, String)> = Vec::new();
    let block = help
        .lines()
        .skip_while(|line| !line.starts_with("Exit status"))
        .skip(2)
        .take_while(|line| !line.is_empty());
    for line in block {
        match (line.strip_prefix("     "), rows.last_mut()) {
            (Some(more), Some((_, text))) => {
                text.push(' ');
                text.push_str(more);
            }
            _ => {
                let (status, text) = line.trim_start().split_once("  ").unwrap();
                rows.push((status.parse().unwrap(), text.to_owned()));
            }
        }
    }
    rows
}

#[test]
fn the_help_s_exit_status_table_holds_for_an_absent_input_a_refused_word_and_a_closed_standard_error()
 {
    use std::os::unix::process::CommandExt;
    const STANDING: &[u8] = b"{\"line\": \"an earlier run's evidence\"}\n";
    const UNDELIVERED: &str =
        "kestrike-soak: standard output: No space left on device (os error 28)\n";
    fn close_standard_error() -> std::io::Result<()> {
        // SAFETY: `close` is async-signal-safe, and descriptor 2 is the forked child's own copy.
        unsafe { libc::close(2) };
        Ok(())
    }
    let closing = |command: &mut Command, closed: bool| {
        if closed {
            // SAFETY: `close_standard_error` runs in the forked child ahead of the exec and makes one `close` call.
            unsafe { command.pre_exec(close_standard_error) };
        }
    };
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", "echo line >&2"]).env_clear();
    let open = shell.output().unwrap();
    closing(&mut shell, true);
    let closed = shell.output().unwrap();
    assert_eq!(
        (open.status.code(), open.stderr, closed.status.success()),
        (Some(0), b"line\n".to_vec(), false),
        "the premise: a shell's write to a closed standard error fails: {closed:?}"
    );
    let dir = scratch("statuses");
    let record = dir.join("mappings");
    let (standing, fresh) = (dir.join("receipt"), dir.join("fresh-receipt"));
    fs::write(&record, b"not a mappings record").unwrap();
    fs::write(&standing, STANDING).unwrap();
    let stand = entries(&dir);
    let table = status_rows(HELP);
    assert_eq!(
        table.iter().map(|&(status, _)| status).collect::<Vec<_>>(),
        [0, 1, 2, 3],
        "the table holds each status the program returns once"
    );
    let whole = HELP.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        whole.contains(
            "A line that standard error refuses, or does not take within the bound, leaves the exit status as it stands."
        ),
        "the help states what a refused line of standard error leaves"
    );
    let absent = "kestrike-soak: reservation inputs: missing KESTRIKE_N_REG\n";
    let word = refused_word("\"version\"");
    let behind_the_word = refused_word("\"check\"");
    let set = declared_set();
    let unwritten =
        "kestrike-soak: format-set: writing the answer: No space left on device (os error 28)\n";
    struct Ending<'a> {
        row: &'a str,
        words: &'a [&'a str],
        full_output: bool,
        status: i32,
        printed: &'a str,
        line: &'a str,
        stated: &'a [&'a str],
    }
    let rows = [
        Ending {
            row: "an absent input",
            words: &[],
            full_output: false,
            status: 2,
            printed: "",
            line: absent,
            stated: &[
                "a usage error",
                "A refused word, a missing or invalid environment value",
                "the run makes no receipt",
            ],
        },
        Ending {
            row: "a refused word",
            words: &["version"],
            full_output: false,
            status: 2,
            printed: "",
            line: &word,
            stated: &[
                "a word of the command line it does not take",
                "a receipt that stands keeps its bytes",
            ],
        },
        Ending {
            row: "a word behind format-set",
            words: &["format-set", "check"],
            full_output: false,
            status: 2,
            printed: "",
            line: &behind_the_word,
            stated: &["a word of the command line it does not take"],
        },
        Ending {
            row: "the help text",
            words: &["--help"],
            full_output: false,
            status: 0,
            printed: HELP,
            line: "",
            stated: &["For --help or -h, this text stands on standard output."],
        },
        Ending {
            row: "the help text on a standard output that refuses writes",
            words: &["--help"],
            full_output: true,
            status: 3,
            printed: "",
            line: UNDELIVERED,
            stated: &["for --help or -h the write of this text, returned an error"],
        },
        Ending {
            row: "the declared set",
            words: &["format-set"],
            full_output: false,
            status: 0,
            printed: &set,
            line: "",
            stated: &["For format-set, the set stands on standard output."],
        },
        Ending {
            row: "the declared set on a standard output that refuses writes",
            words: &["format-set"],
            full_output: true,
            status: 2,
            printed: "",
            line: unwritten,
            stated: &[
                "For format-set, the executable could not be read, and standard output holds no set, or the set could not be written",
                "one line on standard error, `kestrike-soak: format-set: ` and the cause, says which",
                "where it cannot be set, the program ends with this status ahead of any word and of any read of its executable, and the line on standard error is `kestrike-soak: SIGXFSZ: ` and the error",
            ],
        },
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for ending in rows {
        let Ending {
            row,
            words,
            full_output: full,
            status,
            printed,
            line,
            stated: phrases,
        } = ending;
        let stated = &table
            .iter()
            .find(|&&(stated, _)| stated == status)
            .unwrap()
            .1;
        for phrase in phrases {
            assert!(
                stated.contains(phrase),
                "{row}: the row of {status} holds {phrase:?}: {stated}"
            );
        }
        for stream in ["open", "closed", "refusing"] {
            let receipt = if words.is_empty() { &fresh } else { &standing };
            let mut command = soak_command(&record, receipt, "1");
            if words.is_empty() {
                command.env_remove("KESTRIKE_N_REG");
            } else {
                command.args(words);
            }
            if full {
                let refusing = fs::OpenOptions::new().write(true).open("/dev/full");
                command.stdout(refusing.unwrap());
            }
            closing(&mut command, stream == "closed");
            if stream == "refusing" {
                use std::io::Write;
                let mut refusing = fs::OpenOptions::new()
                    .write(true)
                    .open("/dev/full")
                    .unwrap();
                assert_eq!(
                    refusing.write(b"x").unwrap_err().raw_os_error(),
                    Some(libc::ENOSPC),
                    "the premise: the standard error handed to the run refuses writes"
                );
                command.stderr(refusing);
            }
            let output = command.output().unwrap();
            seen.push((
                (row, stream),
                output.status.code(),
                String::from_utf8_lossy(&output.stdout).into_owned(),
                String::from_utf8_lossy(&output.stderr).into_owned(),
                fs::read(&standing).unwrap(),
                entries(&dir),
            ));
            expected.push((
                (row, stream),
                Some(status),
                printed.to_owned(),
                if stream != "open" {
                    String::new()
                } else {
                    line.to_owned()
                },
                STANDING.to_vec(),
                stand.clone(),
            ));
        }
    }
    assert_eq!(
        seen, expected,
        "((the row, standard error open, closed at the exec or refusing writes), the exit status, standard output, standard error, the \
         standing receipt's bytes, the state directory's entries)"
    );
}

#[test]
fn a_receipt_at_dev_stderr_on_a_regular_file_writes_at_an_offset_of_its_own_as_the_help_states() {
    const LINES: &[u8] = b"kestrike-soak: inputs in force: mode soak; KESTRIKE_SOAK_SECONDS=1 (given); \
          KESTRIKE_SOAK_SEED=1 (default); KESTRIKE_ALLOW_NO_IOMMU=off (default); KESTRIKE_N_REG=3 (given); \
          KESTRIKE_N_RESV=2 (given); KESTRIKE_T_REPORT=10 (given); KESTRIKE_T_PA=20 (given); \
          KESTRIKE_N_RETRY=1 (given); KESTRIKE_SERVING_WINDOW_US=1000 (given); \
          KESTRIKE_REPORT_PERIOD_US=100 (given); KESTRIKE_CLOCK_ERROR_US=0 (given)\n\
          kestrike-soak: mappings: Version\n";
    let stood = b"bytes that stood in the file ahead of the run\n".repeat(20);
    assert!(stood.len() > LINES.len(), "premise: they outlast its lines");
    let dir = scratch("stderr-receipt");
    let record = dir.join("mappings");
    fs::write(&record, b"not a mappings record").unwrap();
    let errors = dir.join("errors");
    fs::write(&errors, &stood).unwrap();
    let stream = fs::OpenOptions::new().write(true).open(&errors).unwrap();
    let output = soak_command(&record, Path::new("/dev/stderr"), "1")
        .stderr(stream)
        .output()
        .unwrap();
    let mut left = LINES.to_vec();
    left.extend_from_slice(&stood[LINES.len()..]);
    assert_eq!(
        (
            output.status.code(),
            String::from_utf8(fs::read(&errors).unwrap()).unwrap()
        ),
        (Some(2), String::from_utf8(left).unwrap()),
        "the refused run's lines stand at the stream's own offset, over the file's first bytes, and the \
         receipt's open and the refusal emptied nothing"
    );
    let whole = HELP.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        whole.contains(
            "names a regular file, the receipt opens that file with a write offset of its own: receipt records \
             and the lines the program writes to that stream overwrite each other"
        ),
        "the help states what a regular file behind a standard stream gets"
    );
}

/// The crate's non-test binaries against the chaos catalog.
mod chaos {
    use std::fs;
    use std::path::Path;

    fn name_of(path: &Path) -> String {
        path.file_stem().unwrap().to_str().unwrap().to_owned()
    }

    /// The binary sources under `dir`, by target name: each entry is a
    /// regular `NAME.rs` file or a directory `NAME` that holds a regular
    /// `main.rs`, the two layouts Cargo builds a binary from, with a UTF-8
    /// name. Any other entry is refused by its path.
    fn bin_sources(dir: &Path) -> Result<Vec<String>, String> {
        let mut sources = Vec::new();
        for entry in fs::read_dir(dir).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            let kind = entry
                .file_type()
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let name =
                if kind.is_file() && path.extension().is_some_and(|extension| extension == "rs") {
                    path.file_stem()
                } else if kind.is_dir()
                    && fs::symlink_metadata(path.join("main.rs")).is_ok_and(|meta| meta.is_file())
                {
                    path.file_name()
                } else {
                    None
                };
            let name = name.and_then(|name| name.to_str()).ok_or_else(|| {
                format!("{} is not a regular .rs source or a directory with a regular main.rs, named in UTF-8", path.display())
            })?;
            sources.push(name.to_owned());
        }
        sources.sort();
        Ok(sources)
    }

    /// Whether `manifest` may declare a binary target: after a leading byte
    /// order mark, a line other than a comment that, without whitespace and
    /// quotes, opens a `[[bin]]` table or sets `bin`, or a table header or
    /// key that holds a backslash, an escape this reading leaves undecoded.
    fn declares_bin(manifest: &str) -> bool {
        let lines = manifest.trim_start_matches('\u{feff}').lines();
        lines
            .filter(|line| !line.trim_start().starts_with('#'))
            .any(|line| {
                let bare: String = line
                    .chars()
                    .filter(|c| !c.is_whitespace() && !matches!(c, '"' | '\''))
                    .collect();
                let key = bare.split('=').next().unwrap_or_default();
                let escaped = (bare.starts_with('[') || bare.contains('=')) && key.contains('\\');
                bare.starts_with("[[bin]]") || bare.starts_with("bin=") || escaped
            })
    }

    /// The bytes of the regular file at `path`, opened once without
    /// following a symlink at its last component or waiting on a FIFO: a
    /// little-endian ELF64 executable or shared object, whose 64-byte
    /// header is complete and whose section header table, a nonzero count
    /// of 64-byte entries, starts past the header and ends at the last byte
    /// read. Linkers write that table last, so every shorter copy of an
    /// accepted file is refused, and so is a file with bytes after its
    /// table.
    fn artifact(path: &Path) -> Result<Vec<u8>, String> {
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        let mut bytes = Vec::new();
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .and_then(|mut file| match file.metadata()?.is_file() {
                true => file.read_to_end(&mut bytes),
                false => Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "not a regular file",
                )),
            })
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let whole = bytes.get(..64).is_some_and(|header| {
            let field = |at: usize, width: usize| {
                header[at..at + width]
                    .iter()
                    .rev()
                    .fold(0u64, |value, &byte| value << 8 | u64::from(byte))
            };
            let (offset, entry, count) = (field(0x28, 8), field(0x3A, 2), field(0x3C, 2));
            let end = offset.checked_add(entry * count);
            header.starts_with(b"\x7fELF\x02\x01")
                && matches!(field(0x10, 2), 2 | 3)
                && field(0x34, 2) == 64
                && entry == 64
                && offset >= 64
                && count > 0
                && end.is_some_and(|end| end == bytes.len() as u64)
        });
        match whole {
            true => Ok(bytes),
            false => Err(format!("{} is not a whole ELF file", path.display())),
        }
    }

    /// The chaos catalog's mark, reversed. The scan reverses it at run time, so
    /// this test executable holds no copy of the needle, and a library guard
    /// checks that it reverses to the catalog's mark.
    const REVERSED_MARK: &str = "golatac tniop soahc ekirtsek";

    /// The simulated worlds' control mark, reversed for the same reason, and
    /// held equal to the library's reversed copy by a guard in the library's
    /// bundle tests.
    const REVERSED_CONTROL_MARK: &str = "kram eliforp lortnoc ekirtsek";

    /// Beside the binaries under `src/bin`, the manifest must contain exactly one `[[bin]]` table,
    /// matching `MEASURE_TABLE` verbatim.
    const MEASURE_TABLE: &str = "[[bin]]\nname = \"kestrike-measure\"\npath = \"src/bin/kestrike-measure.rs\"\nrequired-features = [\"measure\"]\ntest = false\n";

    /// The one table more that the census admits, verbatim and once: the end-to-end
    /// benchmark's program, whose root stands with its files outside `src`.
    const END_TO_END_TABLE: &str = "[[bin]]\nname = \"kestrike-end-to-end\"\npath = \"benches/end_to_end/kestrike-end-to-end.rs\"\n";

    /// Cargo builds each scanned binary without `cfg(test)`. The test fails for a
    /// binary whose bytes hold the chaos catalog's mark or the simulated worlds'
    /// control mark.
    #[test]
    fn no_binary_holds_a_chaos_point() {
        let needle: String = REVERSED_MARK.chars().rev().collect();
        let control: String = REVERSED_CONTROL_MARK.chars().rev().collect();
        // A reversed needle could make the scan pass even when a binary
        // contains the forward mark.
        assert!(
            needle.starts_with("kestrike ") && needle.ends_with(" catalog"),
            "the scan searches for the forward mark, not for {needle:?}"
        );
        assert!(
            control.starts_with("kestrike ") && control.ends_with(" mark"),
            "the scan searches for the forward control mark, not for {control:?}"
        );
        let scanned = [
            env!("CARGO_BIN_EXE_kestrike-bind"),
            env!("CARGO_BIN_EXE_kestrike-client"),
            env!("CARGO_BIN_EXE_kestrike-end-to-end"),
            env!("CARGO_BIN_EXE_kestrike-inspect"),
            env!("CARGO_BIN_EXE_kestrike-record"),
            env!("CARGO_BIN_EXE_kestrike-soak"),
        ];
        let names: Vec<String> = scanned
            .iter()
            .map(|binary| name_of(Path::new(binary)))
            .collect();
        let sources =
            bin_sources(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src/bin"))).unwrap();
        let measure = sources
            .iter()
            .filter(|name| *name == "kestrike-measure")
            .count();
        let mut sources: Vec<String> = sources
            .into_iter()
            .filter(|name| name != "kestrike-measure")
            .collect();
        let manifest =
            fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
        assert!(
            measure == 1 && manifest.matches(MEASURE_TABLE).count() == 1,
            "the manifest declares the measure binary's source once, in its one table"
        );
        let manifest = manifest.replacen(MEASURE_TABLE, "", 1);
        let admitted = manifest.matches(END_TO_END_TABLE).count();
        let manifest = manifest.replacen(END_TO_END_TABLE, "", 1);
        assert!(
            admitted == 1
                && !declares_bin(&manifest)
                && !Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src/main.rs")).exists(),
            "every binary of the crate is a source under src/bin, but for the one table of the end-to-end program"
        );
        sources.push("kestrike-end-to-end".to_owned());
        sources.sort();
        assert_eq!(
            sources, names,
            "the scan reads {names:?}, one binary per source under src/bin and one for the admitted table"
        );
        for binary in scanned {
            let bytes = artifact(Path::new(binary)).unwrap();
            assert!(
                memchr::memmem::find(&bytes, needle.as_bytes()).is_none(),
                "{binary} holds the chaos catalog's mark"
            );
            assert!(
                memchr::memmem::find(&bytes, control.as_bytes()).is_none(),
                "{binary} holds the simulated worlds' control mark"
            );
        }
    }

    /// A binary is read whole, and so is a small executable header with two
    /// section entries and nothing after them. That binary without its last
    /// byte, and copies of the header that differ in one checked field, end
    /// short of the header, inside the table or one byte before its end, or
    /// hold a byte after the table, are each refused as not a whole ELF
    /// file, and a symlink to it is refused. A FIFO with no writer is
    /// refused as not a regular file within a deadline.
    #[test]
    fn the_scan_refuses_an_artifact_it_cannot_read_whole() {
        let dir = super::scratch("artifact");
        {
            let binary = Path::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
            let read = artifact(binary).unwrap();
            assert!(
                read == fs::read(binary).unwrap(),
                "{} is read whole",
                binary.display()
            );
            fs::write(dir.join("binary"), &read[..read.len() - 1]).unwrap();
            let refusal = artifact(&dir.join("binary"));
            assert!(
                refusal
                    .as_ref()
                    .is_err_and(|error| error.ends_with("is not a whole ELF file")),
                "the binary without its last byte: {:?}",
                refusal.map(|bytes| bytes.len())
            );
        }
        let mut elf = vec![0; 64 + 2 * 64];
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        elf[0x10] = 3;
        elf[0x28] = 64;
        elf[0x34] = 64;
        elf[0x3A] = 64;
        elf[0x3C] = 2;
        fs::write(dir.join("elf"), &elf).unwrap();
        let read = artifact(&dir.join("elf")).unwrap();
        assert!(read == elf, "the header is read whole");
        let changed = |at: usize, value: &[u8]| {
            let mut copy = elf.clone();
            copy[at..at + value.len()].copy_from_slice(value);
            copy
        };
        for (case, bytes) in [
            ("short", elf[..60].to_vec()),
            ("magic", changed(1, b"G")),
            ("class", changed(4, &[1])),
            ("order", changed(5, &[2])),
            ("type", changed(0x10, &[1])),
            ("header", changed(0x34, &[0])),
            ("entry", changed(0x3A, &[0])),
            ("width", changed(0x3A, &[32])),
            ("count", changed(0x3C, &[0])),
            ("overlap", changed(0x28, &[0])),
            ("overflow", changed(0x28, &(u64::MAX - 63).to_le_bytes())),
            ("cut", elf[..64 + 64 + 1].to_vec()),
            ("shorter", elf[..elf.len() - 1].to_vec()),
            ("trailing", [&elf[..], &[0xAB]].concat()),
        ] {
            fs::write(dir.join(case), bytes).unwrap();
            let refusal = artifact(&dir.join(case));
            assert!(
                refusal
                    .as_ref()
                    .is_err_and(|error| error.ends_with("is not a whole ELF file")),
                "{case}: {:?}",
                refusal.map(|bytes| bytes.len())
            );
        }
        std::os::unix::fs::symlink(dir.join("elf"), dir.join("link")).unwrap();
        assert!(artifact(&dir.join("link")).is_err(), "the link is read");
        let fifo = dir.join("fifo");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `name` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let (send, refused) = std::sync::mpsc::channel();
        std::thread::spawn(move || send.send(artifact(&fifo)));
        let refusal = refused
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the FIFO's open waits for a writer");
        assert!(
            refusal
                .as_ref()
                .is_err_and(|error| error.ends_with("not a regular file")),
            "{:?}",
            refusal.map(|bytes| bytes.len())
        );
    }

    /// `NAME.rs` and `NAME/main.rs` each name one binary. A directory
    /// without a regular `main.rs`, a symlink, a file other than `.rs` and a
    /// source whose name is not UTF-8 are each refused beside a regular
    /// source.
    #[test]
    fn the_scan_refuses_a_bin_entry_other_than_a_rust_source() {
        use std::os::unix::ffi::OsStrExt;
        let nested = super::scratch("nested");
        fs::create_dir(nested.join("tool")).unwrap();
        fs::write(nested.join("tool/main.rs"), "").unwrap();
        assert_eq!(bin_sources(&nested), Ok(vec!["tool".to_owned()]));
        let unnamed = std::ffi::OsStr::from_bytes(b"\xff.rs");
        for case in ["dir.rs", "link.rs", "text.txt", "unnamed"] {
            let dir = super::scratch(case);
            fs::write(dir.join("main.rs"), "").unwrap();
            assert_eq!(bin_sources(&dir), Ok(vec!["main".to_owned()]));
            match case {
                "dir.rs" => fs::create_dir(dir.join(case)).unwrap(),
                "link.rs" => {
                    std::os::unix::fs::symlink(dir.join("main.rs"), dir.join(case)).unwrap()
                }
                "unnamed" => fs::write(dir.join(unnamed), "").unwrap(),
                _ => fs::write(dir.join(case), "").unwrap(),
            }
            assert!(bin_sources(&dir).is_err(), "{case} passes as a source");
        }
    }

    /// Every spelling of a binary target the manifest can hold is refused,
    /// an escaped key and a header after a byte order mark included.
    #[test]
    fn the_scan_refuses_every_spelling_of_a_bin_target() {
        for manifest in [
            "[[bin]]",
            "[[ bin ]]",
            "[[\"bin\"]]",
            "bin = [{ name = \"x\" }]",
            "\"bin\" = []",
            "[[\"b\\u0069n\"]]",
            "\"b\\u0069n\" = []",
            "\u{feff}[[bin]]",
        ] {
            assert!(declares_bin(manifest), "{manifest:?} passes");
        }
        assert!(!declares_bin(
            "[package]\nname = \"kestrike\"\nautobins = true\n# a \\ b = c\n"
        ));
    }
}

#[test]
fn a_misspelled_input_name_is_a_usage_error_that_names_both_names_and_touches_no_file() {
    let dir = scratch("misspelled");
    let record = dir.join("mappings");
    fs::write(&record, b"the binding record").unwrap();
    let receipt = dir.join("receipt");
    for (given, input) in [
        ("KESTRIKE_SOAK_SECOND", "KESTRIKE_SOAK_SECONDS"),
        ("KESTRIKE_SOAK_SEDE", "KESTRIKE_SOAK_SEED"),
        ("KESTRIKE_SOAK_SEDXE", "KESTRIKE_SOAK_SEED"),
        ("kestrike_allow_no_iommu", "KESTRIKE_ALLOW_NO_IOMMU"),
        ("KESTRIKE_DEVICE_ACCEPTENCE", "KESTRIKE_DEVICE_ACCEPTANCE"),
    ] {
        let output = soak_command(&record, &receipt, "1")
            .env(given, "1")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert_eq!(
            stderr,
            format!(
                "kestrike-soak: {given} is set and is no input of this command; the nearest input by spelling is {input}\n"
            )
        );
        assert!(output.stdout.is_empty());
        assert!(!receipt.exists(), "no receipt for a refused run");
        assert!(
            !dir.join("bind.lock").exists(),
            "no owner lock for a refused run"
        );
        assert!(
            !dir.join("soak-store").exists(),
            "no store for a refused run"
        );
        assert_eq!(fs::read(&record).unwrap(), b"the binding record");
    }
}

#[test]
fn a_misspelled_no_iommu_switch_is_refused_beside_the_acceptance_selector() {
    let dir = scratch("selector");
    let record = dir.join("mappings");
    fs::write(&record, b"the binding record").unwrap();
    let output = acceptance_command("1", Some(&record))
        .env("KESTRIKE_ALLOW_NO_IOMU", "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert_eq!(
        stderr,
        "kestrike-soak: KESTRIKE_ALLOW_NO_IOMU is set and is no input of this command; the nearest input by spelling is KESTRIKE_ALLOW_NO_IOMMU\n"
    );
    assert!(
        !dir.join("bind.lock").exists(),
        "no owner lock for a refused run"
    );
}

#[test]
fn a_near_name_of_bytes_that_are_not_ascii_or_not_utf_8_is_a_usage_error_that_touches_no_file() {
    use std::os::unix::ffi::OsStrExt;
    let dir = scratch("near-bytes");
    let record = dir.join("mappings");
    fs::write(&record, b"the binding record").unwrap();
    for (name, given, input) in [
        (
            &b"KESTRIKE_SOAK_SECOND\xff"[..],
            r"KESTRIKE_SOAK_SECOND\xff, a name that is not UTF-8,",
            "KESTRIKE_SOAK_SECONDS",
        ),
        (
            "KESTRIKE_DEVICE_ACCEPTANCÉ".as_bytes(),
            r"KESTRIKE_DEVICE_ACCEPTANC\xc3\x89",
            "KESTRIKE_DEVICE_ACCEPTANCE",
        ),
        (
            b"KESTRIKE_SOAK_SEED\n",
            r"KESTRIKE_SOAK_SEED\n",
            "KESTRIKE_SOAK_SEED",
        ),
    ] {
        let output = soak_command(&record, &dir.join("receipt"), "1")
            .env(std::ffi::OsStr::from_bytes(name), "1")
            .output()
            .unwrap();
        assert_eq!(
            (output.status.code(), String::from_utf8_lossy(&output.stderr)),
            (
                Some(2),
                format!(
                    "kestrike-soak: {given} is set and is no input of this command; the nearest input by spelling is {input}\n"
                )
                .into()
            )
        );
        assert_eq!(entries(&dir), ["mappings"], "{given}");
    }
}

#[test]
fn the_acceptance_selector_beside_an_input_of_the_soak_run_is_a_usage_error_that_touches_no_file() {
    let dir = scratch("selector-beside");
    let record = dir.join("mappings");
    fs::write(&record, b"the binding record").unwrap();
    let receipt = dir.join("receipt");
    let output = soak_command(&record, &receipt, "1")
        .env("KESTRIKE_DEVICE_ACCEPTANCE", "1")
        .output()
        .unwrap();
    assert_eq!(
        (output.status.code(), String::from_utf8_lossy(&output.stderr)),
        (
            Some(2),
            "kestrike-soak: KESTRIKE_DEVICE_ACCEPTANCE is set beside KESTRIKE_SOAK_RECEIPT, an input of the soak run; the device acceptance mode takes KESTRIKE_MAPPINGS and KESTRIKE_ALLOW_NO_IOMMU alone, so unset KESTRIKE_DEVICE_ACCEPTANCE for a soak run or the soak run's inputs for the device acceptance mode\n".into()
        )
    );
    assert!(output.stdout.is_empty());
    assert_eq!(
        entries(&dir),
        ["mappings"],
        "no receipt, lock or store for a refused run"
    );
}

fn other_format_refusal(state: &std::path::Path, format: u32) -> String {
    let state = fs::canonicalize(state).unwrap();
    format!(
        "kestrike-soak: mappings: OtherVersion {{ record: {format}, build: 5 }}\n\
         kestrike-soak: remedy: the record holds mappings format {format} in its format= line, and this build \
         reads formats 4 to 5 and writes format 5; this line clears no release and no bind: run no reset and take no \
         other state directory to get past it; step 9 of RB-wave states when a host crosses and when it is \
         withheld, a host on which a hosted client ran on this boot and a host whose record names a network \
         interface among them; this build did not write the record, and that step withholds a host whose \
         installed build is not the writer: release nothing, install nothing and escalate with this \
         output and a listing of the state directory to the owner of the host's bindings; within that \
         step the release is the act of the build that wrote the record, and the escalation rules \
         whether that build is installed again; the record is {}/mappings, and a kestrike-bind that writes \
         format {format} and answers --version prints family=Mappings with writes={format}-{format}, and a \
         build from before that answer refuses --version with a usage line and exit status 2\n",
        state.display()
    )
}

#[test]
fn the_device_acceptance_mode_refuses_a_record_of_another_format_as_the_soak_run_does() {
    let dir = scratch("acceptance-other-format");
    let record = dir.join("mappings");
    let text = "format=3\nan earlier build's mappings record\n";
    fs::write(&record, text).unwrap();
    let output = acceptance("1", Some(&record));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert_eq!(stderr, other_format_refusal(&dir, 3));
    assert!(output.stdout.is_empty());
    assert_eq!(fs::read_to_string(&record).unwrap(), text);
    assert_eq!(entries(&dir), ["bind.lock", "mappings"]);
}

#[test]
fn a_run_past_its_owner_lock_prints_its_inputs_in_force_and_a_refused_one_keeps_an_earlier_receipt()
{
    use std::os::unix::ffi::OsStrExt;
    let dir = scratch("in-force");
    let record = dir.join("mappings");
    let receipt = dir.join("receipt");
    let earlier = b"{\"line\": \"an earlier run's receipt\"}\n";
    fs::write(&receipt, earlier).unwrap();
    for (text, refused) in [
        (None, "kestrike-soak: mappings: Io("),
        (
            Some("format=0\nnot this build's mappings record\n"),
            "kestrike-soak: mappings: Version\n",
        ),
        (
            Some("format=3\nan earlier build's mappings record\n"),
            &*other_format_refusal(&dir, 3),
        ),
    ] {
        if let Some(text) = text {
            fs::write(&record, text).unwrap();
        }
        let output = soak_command(&record, &receipt, "1")
            .env_remove("KESTRIKE_SOAK_SECONDS")
            .env("KESTRIKE_SOAK_SEED", "9")
            .env(
                "KESTRIKE_ALLOW_NO_IOMMU",
                std::ffi::OsStr::from_bytes(b"1\xff"),
            )
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert_eq!(
            stderr.lines().next().unwrap_or_default(),
            "kestrike-soak: inputs in force: mode soak; KESTRIKE_SOAK_SECONDS=60 (default); KESTRIKE_SOAK_SEED=9 (given); \
             KESTRIKE_ALLOW_NO_IOMMU=off (given); KESTRIKE_N_REG=3 (given); KESTRIKE_N_RESV=2 (given); \
             KESTRIKE_T_REPORT=10 (given); KESTRIKE_T_PA=20 (given); KESTRIKE_N_RETRY=1 (given); \
             KESTRIKE_SERVING_WINDOW_US=1000 (given); KESTRIKE_REPORT_PERIOD_US=100 (given); \
             KESTRIKE_CLOCK_ERROR_US=0 (given)"
        );
        let refusal = after_inputs(&stderr);
        assert!(refusal.starts_with(refused), "{refusal}");
        assert_eq!(fs::read(&receipt).unwrap(), earlier, "{refusal}");
    }
}

fn within(mut child: std::process::Child, limit: std::time::Duration) -> Output {
    let started = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > limit {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("the run was still at work after {limit:?}");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child.wait_with_output().unwrap()
}

#[test]
fn a_receipt_that_takes_no_byte_leaves_a_refused_run_its_refusal_with_no_wait() {
    let dir = scratch("receipt-takes-nothing");
    let record = dir.join("mappings");
    fs::write(&record, b"not a mappings record").unwrap();
    let (_reader, writer) = stalled();
    use std::os::fd::AsRawFd;
    let full = PathBuf::from(format!(
        "/proc/{}/fd/{}",
        std::process::id(),
        writer.as_raw_fd()
    ));
    for receipt in [full.as_path(), Path::new("/dev/full")] {
        let child = soak_command(&record, receipt, "1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let output = within(child, kestrike::soak::SMOKE.patience / 2);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(
            after_inputs(&stderr).starts_with("kestrike-soak: mappings: "),
            "{}: {stderr}",
            receipt.display()
        );
        let lock = fs::File::open(dir.join("bind.lock")).unwrap();
        lock.try_lock()
            .expect("the refused run left the owner lock");
        // The unlock ends the lock for every holder of the open file. A child that a sibling
        // case starts holds every open file of this process until it executes, so behind a
        // close alone the lock could stand on, and the next round's run takes it.
        lock.unlock()
            .expect("premise: the case gives the lock back");
    }
}

#[test]
fn a_stalled_standard_error_holds_a_refused_run_for_its_notice_s_second_and_its_final_line_s_bound()
{
    let dir = scratch("stalled-notice");
    let record = dir.join("mappings");
    fs::write(&record, b"not a mappings record").unwrap();
    let (_reader, writer) = stalled();
    let bound = kestrike::soak::SMOKE.patience;
    let started = std::time::Instant::now();
    let child = soak_command(&record, &dir.join("receipt"), "1")
        .stderr(writer)
        .spawn()
        .unwrap();
    let status = within(child, bound * 2).status;
    let waited = started.elapsed();
    assert_eq!(status.code(), Some(2), "{status}");
    let notice = std::time::Duration::from_secs(1);
    let margin = std::time::Duration::from_secs(15);
    assert!(
        waited >= bound + notice && waited < bound + notice + margin,
        "{waited:?}"
    );
}

#[test]
fn a_receipt_whose_file_takes_no_further_block_exits_2_at_the_open_and_keeps_an_earlier_receipt() {
    use std::os::unix::process::CommandExt;
    let dir = scratch("receipt-no-room");
    let record = dir.join("mappings");
    fs::write(&record, b"not a mappings record").unwrap();
    let earlier = b"{\"line\": \"an earlier run's receipt\"}\n";
    let bytes = earlier.len() as libc::rlim_t;
    let (standing, fresh) = (dir.join("receipt"), dir.join("fresh"));
    fs::write(&standing, earlier).unwrap();
    let roomy = soak(&record, &standing, "1");
    let stderr = String::from_utf8_lossy(&roomy.stderr);
    assert!(
        after_inputs(&stderr).starts_with("kestrike-soak: mappings: "),
        "premise: with room the run passes its receipt's open: {stderr}"
    );
    for receipt in [&standing, &fresh] {
        let mut command = soak_command(&record, receipt, "1");
        // SAFETY: Between fork and exec, the closure calls getrlimit and, if getrlimit succeeds, setrlimit. It uses
        // its own stack, takes no lock and allocates nothing.
        unsafe {
            command.pre_exec(move || {
                let mut limit: libc::rlimit = std::mem::zeroed();
                if libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                limit.rlim_cur = bytes;
                match libc::setrlimit(libc::RLIMIT_FSIZE, &limit) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                }
            })
        };
        let output = command.output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert_eq!(
            stderr,
            format!(
                "kestrike-soak: {} has no room for a first line: {}\n",
                receipt.display(),
                std::io::Error::from_raw_os_error(libc::EFBIG)
            ),
            "the refusal stands ahead of the inputs line and of the mappings refusal"
        );
    }
    assert_eq!(fs::read(&standing).unwrap(), earlier);
    assert!(
        fs::symlink_metadata(&fresh).is_err(),
        "the refused open leaves no entry at an absent receipt's name"
    );
}
