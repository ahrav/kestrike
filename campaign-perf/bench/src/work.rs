use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::samples::{PHASES, Samples};
use crate::sha256;

pub(crate) const ROWS: [bool; 5] = [true, false, true, false, true];

pub(crate) fn folded(judge_seed: u64, samples: &Samples) -> String {
    let header = &samples.header;
    let mut text = format!(
        "judge-seed {judge_seed}\nkind {}\nseed {}\nworkload {}\n",
        header.kind, header.seed, header.workload_sha256
    );
    for ((name, distinct), rows) in PHASES.iter().zip(&samples.distinct).zip(ROWS) {
        let _ = writeln!(text, "phase {name}");
        if rows {
            for (op, key, bytes, outcome) in distinct {
                let _ = writeln!(text, "{op} {key} {bytes} {outcome}");
            }
        } else {
            let pairs: BTreeSet<(&str, &str)> = (distinct.iter())
                .map(|(op, _, _, outcome)| (*op, *outcome))
                .collect();
            for (op, outcome) in pairs {
                let _ = writeln!(text, "{op} {outcome}");
            }
        }
    }
    text
}

pub(crate) fn digest(judge_seed: u64, samples: &Samples) -> String {
    sha256::hex(folded(judge_seed, samples).as_bytes())
}
