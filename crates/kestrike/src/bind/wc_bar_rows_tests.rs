//! The mapping check takes the prefetchable memory BAR only from the six base address rows.
//!
//! `Host::check_wc_mapping_by` refuses `Mapping` for a device with no prefetchable BAR, and it takes the
//! prefetchable memory BAR only from the six base address rows of the device's `resource` file, rows 0 to 5.
//! Row 6 is the expansion ROM, which the kernel flags memory and prefetchable, and rows 7 to 12 are the
//! virtual-function BARs; `vfio-pci` maps none of them for user space, so a prefetchable memory row there is
//! no prefetchable BAR.
//!
//! Every test builds the fixture host, puts the fixture ENI on `vfio-pci`, and writes a PAT table that lists
//! `RANGE` write-combining, so the one thing a test varies is the row of the `resource` file that holds
//! `RANGE` and that row's flags. The approved modules of the fixture are loaded, so `LoadedModule` evidence
//! passes whenever the check finds a BAR.
//!
//! - `a_prefetchable_memory_row_past_the_six_bar_rows_is_refused_mapping_under_every_evidence`:
//!   `RANGE` as the only prefetchable memory row in row 6, with the expansion ROM's flags and with a BAR's
//!   flags, and in each of rows 7 to 12. `PatTable`, `LoadedModule` and `Unavailable` evidence each refuse
//!   `WcError::Mapping`.
//! - `the_same_range_in_each_of_the_six_bar_rows_is_the_prefetchable_bar`, the sibling: the same steps with
//!   `RANGE` in each of rows 0 to 5. `PatTable` and `LoadedModule` pass, and `Unavailable` refuses
//!   `Unverifiable`, the answer of an architecture with no evidence once the BAR is found.
//! - `a_resource_file_without_a_prefetchable_memory_row_or_missing_is_refused_mapping`: the plain BAR alone,
//!   an empty file and no file refuse `Mapping` under every evidence.
//! - `a_device_on_ena_is_unverifiable_whichever_row_holds_the_range`: with the driver link left on `ena`, a
//!   file with `RANGE` in a BAR row and a file with it in row 6 both refuse `Unverifiable` under every
//!   evidence, so the driver is judged before the rows.

use std::fs;
use std::os::unix::fs::symlink;

use super::fixture::{ENI_BDF, Fixture};
use super::wc::{MappingEvidence, WcError};

/// Every evidence a host can offer, in the order the tests report them.
const EVIDENCE: [MappingEvidence; 3] = [
    MappingEvidence::PatTable,
    MappingEvidence::LoadedModule,
    MappingEvidence::Unavailable,
];

/// The tested range, as the first two fields of a `resource` row.
const RANGE: &str = "0x00000000fe800000 0x00000000fe8fffff";
/// A 64-bit prefetchable memory BAR's flags.
const BAR_FLAGS: &str = "0x000000000014220c";
/// An expansion ROM's flags: memory, prefetchable, read-only and size-aligned.
const ROM_FLAGS: &str = "0x0000000000046200";
/// The fixture ENI's plain memory BAR, not prefetchable.
const PLAIN: &str = "0x00000000febf8000 0x00000000febfbfff 0x0000000000040200\n";
/// An unused row.
const UNUSED: &str = "0x0000000000000000 0x0000000000000000 0x0000000000000000\n";
/// Rows of a `resource` file: six BARs, the expansion ROM and six virtual-function BARs.
const ROWS: usize = 13;
/// The PAT table that lists `RANGE` write-combining.
const PAT: &str =
    "PAT memtype list:\nPAT: [mem 0x00000000fe800000-0x00000000fe900000] write-combining\n";

/// The fixture host with a PAT table listing `RANGE` write-combining, and the fixture ENI on `vfio-pci`
/// when `vfio` is set, on `ena` otherwise. Its mount table names the whole debug file system beside the whole
/// `sysfs`, the two mounts the PAT table is read under.
fn host(vfio: bool) -> Fixture {
    let fixture = Fixture::new(512);
    fixture.mounts("/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\nproc /proc proc rw 0 0\ndebugfs /sys/kernel/debug debugfs rw 0 0\n");
    fixture.file("sys/kernel/debug/x86/pat_memtype_list", PAT);
    if vfio {
        let driver = fixture.host.sys.join("bus/pci/drivers/vfio-pci");
        fs::remove_file(fixture.host.pci(ENI_BDF).join("driver")).unwrap();
        fs::create_dir_all(&driver).unwrap();
        symlink(&driver, fixture.host.pci(ENI_BDF).join("driver")).unwrap();
    }
    fixture
}

/// A `resource` file of `ROWS` rows whose row `row` holds `RANGE` with `flags`. Row 0 is the plain BAR
/// unless `row` is 0, and every other row is unused.
fn resource(row: usize, flags: &str) -> String {
    (0..ROWS)
        .map(|at| match at {
            at if at == row => format!("{RANGE} {flags}\n"),
            0 => PLAIN.to_owned(),
            _ => UNUSED.to_owned(),
        })
        .collect()
}

/// Writes `text` as the fixture ENI's `resource` file and returns the mapping check's answer under each
/// evidence, in `EVIDENCE`'s order.
fn answers(fixture: &Fixture, text: &str) -> [Result<(), WcError>; 3] {
    fixture.file(&format!("sys/bus/pci/devices/{ENI_BDF}/resource"), text);
    let manifest = Fixture::manifest_of(&fixture.host);
    EVIDENCE.map(|evidence| {
        fixture
            .host
            .check_wc_mapping_by(ENI_BDF, &manifest, evidence)
    })
}

#[test]
fn a_prefetchable_memory_row_past_the_six_bar_rows_is_refused_mapping_under_every_evidence() {
    let fixture = host(true);
    // Premise: the fixture passes when the range is a BAR, so a refusal below is for the row alone.
    let bar = answers(&fixture, &resource(2, BAR_FLAGS));
    let cases = [(6, ROM_FLAGS), (6, BAR_FLAGS)]
        .into_iter()
        .chain((7..ROWS).map(|row| (row, BAR_FLAGS)));
    let observed: Vec<_> = cases
        .map(|(row, flags)| (row, flags, answers(&fixture, &resource(row, flags))))
        .collect();
    drop(fixture);
    assert_eq!(
        bar,
        [Ok(()), Ok(()), Err(WcError::Unverifiable)],
        "premise: the range as BAR 2 is found under PatTable, LoadedModule, Unavailable"
    );
    let refused = [(); 3].map(|()| Err(WcError::Mapping));
    for (row, flags, answers) in observed {
        assert_eq!(
            answers, refused,
            "PatTable, LoadedModule, Unavailable: the only prefetchable memory row is row {row} with flags {flags}, which is no BAR"
        );
    }
}

#[test]
fn the_same_range_in_each_of_the_six_bar_rows_is_the_prefetchable_bar() {
    let fixture = host(true);
    let observed: Vec<_> = (0..6)
        .map(|row| (row, answers(&fixture, &resource(row, BAR_FLAGS))))
        .collect();
    drop(fixture);
    for (row, answers) in observed {
        assert_eq!(
            answers,
            [Ok(()), Ok(()), Err(WcError::Unverifiable)],
            "PatTable, LoadedModule, Unavailable: the range is BAR {row}"
        );
    }
}

#[test]
fn a_resource_file_without_a_prefetchable_memory_row_or_missing_is_refused_mapping() {
    let fixture = host(true);
    let plain = answers(&fixture, &format!("{PLAIN}{}", UNUSED.repeat(ROWS - 1)));
    let empty = answers(&fixture, "");
    fs::remove_file(fixture.host.pci(ENI_BDF).join("resource")).unwrap();
    let manifest = Fixture::manifest_of(&fixture.host);
    let missing = EVIDENCE.map(|evidence| {
        fixture
            .host
            .check_wc_mapping_by(ENI_BDF, &manifest, evidence)
    });
    drop(fixture);
    let refused = [(); 3].map(|()| Err(WcError::Mapping));
    assert_eq!(plain, refused, "the plain BAR alone");
    assert_eq!(empty, refused, "an empty resource file");
    assert_eq!(missing, refused, "no resource file");
}

#[test]
fn a_device_on_ena_is_unverifiable_whichever_row_holds_the_range() {
    let fixture = host(false);
    let bar = answers(&fixture, &resource(2, BAR_FLAGS));
    let rom = answers(&fixture, &resource(6, ROM_FLAGS));
    drop(fixture);
    let unverifiable = [(); 3].map(|()| Err(WcError::Unverifiable));
    assert_eq!(bar, unverifiable, "on ena, the range as BAR 2");
    assert_eq!(rom, unverifiable, "on ena, the range as row 6");
}
