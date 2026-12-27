//! A characterization from its variables to its printed end, for a case that hands in the ids of its own measure.

use std::ffi::OsString;
use std::io::Write;

use super::super::cell::inputs::USAGE;
use super::super::cell::measure::{MARK_PAUSE, clock_us, tagged};
use super::super::cell::record::Ended;
use super::super::cell::said;
use super::super::cell::tools::Printed;
use super::super::io2::measure::load;
use super::admission::admission;
use super::conversion::Table;
use super::end::Stated;
use super::node::{node_of, node_opened};
use super::notes::NOTE;
use super::raw::Raw;
use crate::storage::warm_cycle;

/// Says `why` a run was refused, with the cell's usage text and this driver's note behind it, and gives the exit of a refusal.
fn usage(why: &str) -> i32 {
    said::said(format_args!("characterize: {why}\n{USAGE}\n{NOTE}"));
    2
}

/// Prints the end's lines and then `RECORD` on `out`, and gives the exit: the end's own, or 1 where a write fails.
pub(super) fn printed(ended: &Ended, out: &mut impl Write) -> i32 {
    let lines = ended.measures.iter().try_for_each(|measure| {
        let (tag, text) = measure.split_once(' ').unwrap_or((measure, ""));
        tagged(out, tag, text)
    });
    match lines.and_then(|()| tagged(out, "RECORD", &ended.record.to_string())) {
        Ok(()) => ended.exit,
        Err(error) => {
            said::said(format_args!(
                "characterize: standard output: {:?}",
                error.kind()
            ));
            1
        }
    }
}

/// Runs the class `characterization` over the variables `var` and prints a line for each row of `table` and then `RECORD`. It gives the exit: 0 with every line; 1 with `RECORD` and no line for a run that a tool, a check or the limit ended, whether or not a tool started, and 1 where standard output refuses a write, behind the lines it took; 2 for a refusal ahead of the run's mark or at its install.
///
/// It sets the process's dispositions of `SIGXFSZ` and `SIGCHLD`, and at an unproven end it does not return until the mark stands. So a caller whose variables the admission can pass is an ignored case of its own, which calls `said::entered` first, runs this inside `queued` and ends its process with the exit, since libtest's own failure exits 101.
pub(in super::super) fn characterized(table: Table, var: &dyn Fn(&str) -> Option<OsString>) -> i32 {
    let admission = match admission(var) {
        Ok(admission) => admission,
        Err(reason) => return usage(&reason),
    };
    let stated = Stated {
        executable_sha256: &admission.executable_sha256,
        serial: &admission.serial,
        rate: admission.rate,
        load_start: load(),
    };
    let named = (admission.serial.as_str(), admission.namespace.as_str());
    let raw = Raw {
        table,
        inputs: &admission.inputs,
        kind: &admission.kind,
        tools: &admission.tools,
        fio: &admission.fio,
        fio_sha256: &admission.fio_sha256,
        rdev: admission.rdev,
        node: &|| node_of(&admission.host, named, &node_opened),
        boot: &admission.boot,
        workload: &admission.workload,
        sealing: Some(&admission.lock),
        limit_us: admission.limit_us,
        timed_us: admission.timed_us,
        sums: admission.sums,
        install_run: warm_cycle::install_run(),
    };
    match raw.run(&stated, &mut clock_us, &load) {
        Ok((ended, proven)) => {
            let exit = printed(&ended, &mut Printed);
            // The record is printed first, so the operator reads the end while the lock is still held.
            if !proven {
                raw.mark_held(&mut || std::thread::sleep(MARK_PAUSE));
            }
            exit
        }
        Err(reason) => usage(&reason),
    }
}
