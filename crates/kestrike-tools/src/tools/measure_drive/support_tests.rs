//! What the cases share: a small workload of kind `io2` and its tape.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::measure::tape;
use crate::measure::workload::Workload;

pub(super) const SEED: u64 = 1;

/// The sizes of the kind's workload over 128, so a run of the three phases compares few bytes: 60
/// steady requests at offsets that mostly stand between two turns, a tenth of them misses, and one
/// second of saturation. The tape's open section holds 90 rows, half more than the steady phase
/// takes.
pub(super) const WORKLOAD: &str = r#"{
 "kind": "io2",
 "inputs": [],
 "sizes": {
  "object_bytes": [64, 123, 1883, 63],
  "metadata_bytes": [48, 48, 48, 0],
  "weights": [1, 1, 1, 1],
  "large_object_bytes": 1883,
  "volume_gib": 1,
  "population_objects": 12,
  "keys": "uniform"
 },
 "rates": {"concurrency": 3, "requests_per_second": 30, "miss_share": 0.1, "raw_flush": false},
 "durations": {"steady_s": 2, "saturation_s": 1, "restart_span_s": 3, "refill_cap_s": 1},
 "seeds": [1, 2]
}
"#;

/// The tape of [`WORKLOAD`] for [`SEED`], as the repository's tape writer gives it.
pub(super) fn tape_text() -> String {
    let workload = Workload::read(WORKLOAD.as_bytes()).expect("the workload reads");
    let mut written = Vec::new();
    tape::write(&workload, SEED, &mut written).expect("the tape is written");
    String::from_utf8(written).expect("the tape is UTF-8")
}

/// Writes `text` as the file `name` of `directory` and returns its path.
pub(super) fn written(directory: &Path, name: &str, text: &str) -> PathBuf {
    let path = directory.join(name);
    let mut file = std::fs::File::create_new(&path).expect("the file is made");
    file.write_all(text.as_bytes())
        .expect("the file is written");
    path
}
