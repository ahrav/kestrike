//! A characterization from its variables to its printed end, for a case that hands in the ids of its own measure.

use std::ffi::OsString;
use std::io::Write;
use std::sync::mpsc::{self, TryRecvError};

use super::super::cell::inputs::USAGE;
use super::super::cell::measure::{MARK_PAUSE, clock_us, inside, tagged};
use super::super::cell::record::Ended;
use super::super::cell::said;
use super::super::cell::tools::Printed;
use super::super::io2::measure::load;
use super::admission::admission;
use super::conversion::{Table, table_admitted};
use super::end::Stated;
use super::left::adopting;
use super::node::{host_class, node_of, node_opened};
use super::notes::NOTE;
use super::own_node::made;
use super::raw::Raw;
use crate::storage::warm_cycle;

/// Says `why` a run was refused, with the cell's usage text and this driver's note behind it, and gives the exit of a refusal.
fn usage(why: &str) -> i32 {
    said::said(format_args!("characterize: {why}\n{USAGE}\n{NOTE}"));
    2
}

/// The microseconds that a run waits for standard output to take its print, behind the end of the mark's hold: an hour. The print is the one copy of `RECORD`, so the bound is one that a reader which is only slow keeps.
pub(super) const PRINT_WAIT_US: u64 = 60 * 60 * 1_000_000;

/// Prints the end's lines and then `RECORD` on `out`, up to the first write that fails.
pub(super) fn lines_written(ended: &Ended, out: &mut impl Write) -> std::io::Result<()> {
    ended.measures.iter().try_for_each(|measure| {
        let (tag, text) = measure.split_once(' ').unwrap_or((measure, ""));
        tagged(out, tag, text)
    })?;
    tagged(out, "RECORD", &ended.record.to_string())
}

/// Prints `ended` on `out` beside `hold`, which writes the mark of an unproven end until it stands, and gives the exit: the end's own, or 1 where a write fails, where no thread starts for the print, where that thread ends with no result, which ends the wait at once, and where the print is not whole [`PRINT_WAIT_US`] behind the hold's end by `clock`, which is read ahead of each look with a `pause` between two. Of each of the four it says one line on the caller's thread, whose queue keeps it until the locks are free. The hold has no bound. A print that is not taken keeps its thread, which ends with the process and holds no lock.
///
/// The print's thread dates its end by `dated`, one read of the clock that `clock` reads, behind the last write. A print is whole by the bound where that time lies at or ahead of it, whatever the time of the look that finds it: a look ahead of the bound can find nothing and the next one a print that ended between the bound and that look. A print whose end or whose bound has no time is no good run, with a line of its own.
pub(super) fn reported(
    ended: Ended,
    (mut out, dated): (
        impl Write + Send + 'static,
        impl FnOnce() -> Option<u64> + Send + 'static,
    ),
    (clock, pause): (&mut dyn FnMut() -> Option<u64>, &mut dyn FnMut()),
    hold: impl FnOnce(),
) -> i32 {
    let exit = ended.exit;
    let (told, taken) = mpsc::channel();
    let print = move || {
        let wrote = lines_written(&ended, &mut out);
        drop(told.send((wrote, dated())));
    };
    let started = std::thread::Builder::new().spawn(print);
    hold();
    let bound = clock().map(|now| now.saturating_add(PRINT_WAIT_US));
    let untaken = || {
        let seconds = PRINT_WAIT_US / 1_000_000;
        format!(
            "standard output took no whole print within {seconds} seconds behind the run, so what it took is no result"
        )
    };
    let whole = match started {
        Err(error) => Err(format!(
            "the print's thread did not start, so nothing is printed: {:?}",
            error.kind()
        )),
        Ok(_) => loop {
            let late = !bound.is_some_and(|bound| inside(clock(), bound));
            match taken.try_recv() {
                Ok((Err(error), _)) => break Err(format!("standard output: {:?}", error.kind())),
                Ok((Ok(()), end)) => {
                    break match end.zip(bound) {
                        Some((end, bound)) if end <= bound => Ok(()),
                        Some(_) => Err(untaken()),
                        None => Err("the clock was not read at the print's end or ahead of the wait for it, so what standard output took is no result".to_owned()),
                    };
                }
                Err(TryRecvError::Disconnected) => {
                    break Err("the print's thread ended ahead of the whole print, so what standard output took is no result".to_owned());
                }
                Err(_) if late => break Err(untaken()),
                Err(_) => pause(),
            }
        },
    };
    match whole {
        Ok(()) => exit,
        Err(why) => {
            said::said(format_args!("characterize: {why}"));
            1
        }
    }
}

/// The reading that [`Raw::wall`] names, or nothing where the host gives none.
fn wall_us() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_REALTIME).map(|ticks| ticks / 1_000)
}

/// Runs the class `characterization` over the variables `var` and prints a line for each row of `table` and then `RECORD`, on standard output alone. It gives the exit: 0 with every line; 1 with `RECORD` and no line for a run that a tool, a check or the limit ended, whether or not a tool started, and 1 where standard output refuses a write or takes no whole print within [`PRINT_WAIT_US`], behind the lines it took, with `RECORD` missing, cut short or, at that bound, whole, and where the print's end is not dated; 2 for a refusal ahead of the run's mark or at its install, that of a table that [`table_admitted`] refuses among them, which reads no variable. At the bound it returns while the print's thread is still in its write, so a reader that then takes the rest can hold every line and a whole `RECORD` beside the exit 1. So take a `RECORD` as a result at exit 0 alone.
///
/// It sets the process's dispositions of `SIGXFSZ` and `SIGCHLD`, makes the process the parent of each descendant that is left in its PID namespace, and takes the end of every child. At an unproven end it does not return until the mark stands. Over the cell of the io2 kind's start commit the wait behind a kill at the limit has no bound, so a tool that does not leave the kernel holds the call past its limit, with no `RECORD`. So a caller whose variables the admission can pass is an ignored case of its own, which calls `said::entered` first, runs this inside `queued` and ends its process with the exit, since libtest's own failure exits 101.
pub(in super::super) fn characterized(table: Table, var: &dyn Fn(&str) -> Option<OsString>) -> i32 {
    if let Err(reason) = table_admitted(table) {
        return usage(&reason);
    }
    let admission = match admission(var) {
        Ok(admission) => admission,
        Err(reason) => return usage(&reason),
    };
    let adopted = match adopting() {
        Ok(adopted) => adopted,
        Err(reason) => return usage(&reason),
    };
    let stated = Stated {
        executable_sha256: &admission.executable_sha256,
        serial: &admission.node.serial,
        rate: admission.rate,
        load_start: load(),
        host_class: host_class(admission.host.sys()),
        length: admission.length,
        wall_start_us: wall_us(),
        raw_depth: &admission.raw_depth,
    };
    let named = (admission.node.serial.as_str(), admission.namespace.as_str());
    let raw = Raw {
        table,
        inputs: &admission.inputs,
        kind: &admission.kind,
        tools: &admission.tools,
        fio: &admission.fio,
        fio_sha256: &admission.fio_sha256,
        rdev: admission.node.rdev,
        make: &made,
        owner: 0,
        node: &|| node_of(&admission.host, named, &node_opened),
        childless: &|clock| adopted.childless(clock),
        boot: &admission.boot,
        wall: &wall_us,
        workload: &admission.workload,
        sealing: Some(admission.lock()),
        limit_us: admission.limit_us,
        timed_us: admission.timed_us,
        sums: admission.sums,
        install_run: warm_cycle::install_run(),
    };
    let mut pause = || std::thread::sleep(MARK_PAUSE / 10);
    match raw.run(&stated, &mut clock_us, &load) {
        Ok((ended, proven)) => reported(
            ended,
            (Printed, clock_us),
            (&mut clock_us, &mut pause),
            || {
                if !proven {
                    raw.mark_held(&mut || std::thread::sleep(MARK_PAUSE));
                }
            },
        ),
        Err(reason) => usage(&reason),
    }
}
