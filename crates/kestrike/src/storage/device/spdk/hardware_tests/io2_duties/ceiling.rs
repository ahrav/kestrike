//! The raw volume's ceilings under the two ids of the fuller capture measure. The ignored case `characterize` runs the raw driver of `io2_ceiling` with this module's table on the kernel node of a Multi-Attach io2 volume. It opens no tenure and plays no row of the measure.

use super::super::cell::measure::queued;
use super::super::cell::said;
use super::super::io2_ceiling::conversion::Table;
use super::super::io2_ceiling::driver::characterized;

/// The raw figure that bounds each of the measure's two rows, both read with a capture pass in flight: the hit's time takes the raw read's 99th percentile and the fill's time the raw write's, as each takes it with no pass, since both arms meet one device.
pub(super) const CEILINGS: Table = &[
    ("hit-latency-p99-duties-capture", "raw-read-p99"),
    ("fill-latency-p99-duties-capture", "raw-write-p99"),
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
