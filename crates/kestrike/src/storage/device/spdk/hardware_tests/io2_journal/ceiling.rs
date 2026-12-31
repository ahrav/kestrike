//! The raw volume's ceilings under the ids of the journal tenure's measure. The ignored case `characterize` runs the raw driver of `io2_ceiling` with this module's table on the kernel node of a Multi-Attach io2 volume. It opens no tenure.

use super::super::cell::measure::queued;
use super::super::cell::said;
use super::super::io2_ceiling::conversion::Table;
use super::super::io2_ceiling::driver::characterized;

/// The raw figure that bounds each measure of the journal tenure: a fill's time takes the raw write's, a hit's the raw read's, with a capture pass in flight as without one, since both meet one device, and the fills' rate takes the raw write rate.
pub(super) const CEILINGS: Table = &[
    ("fill-latency-p99-journal", "raw-write-p99"),
    ("fill-latency-p99-journal-capture", "raw-write-p99"),
    ("hit-latency-p99-journal", "raw-read-p99"),
    ("hit-latency-p99-journal-capture", "raw-read-p99"),
    ("fill-throughput-journal", "raw-write-rate"),
];

/// Ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell: root, a disposable Multi-Attach io2 volume on its kernel node with no binding on record, fio 3.32, a state directory of this cell alone, the serial of that volume in KESTRIKE_CELL_ADMITTED_SERIAL and the KESTRIKE_CELL_* variables of the usage text"]
fn characterize() {
    said::entered();
    std::process::exit(queued(|| {
        characterized(CEILINGS, &|name| std::env::var_os(name))
    }));
}
