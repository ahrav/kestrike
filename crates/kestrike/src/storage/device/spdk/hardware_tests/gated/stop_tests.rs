//! The gated `stop`: the judgment over the facts, the facts as they read behind the cell's own stop over a
//! state directory, and what the case hands that stop.

use std::cell::RefCell;

use super::super::cell::binding::{Binder, spawn_quiet};
use super::super::cell::commands::{
    self, Freed, lifecycle, own_euid, pinned, ruled, state_opened, stop_by, stop_run,
};
use super::super::cell::exercise::{Ended, end_record, open_record, record_name};
use super::super::cell::inputs::Base;
use super::super::cell::measure::{UNSTOPPED, unrecorded_read};
use super::super::cell::owner::Opened;
use super::super::cell::state;
use super::super::cell::units::{Live, Stopped, Units};
use super::commands_tests::custody::{Cycle, Log};
use super::held::{REFUSAL, RETAINED, Refusal, refusal_noted};
use super::stop::{AT_REFUSAL_TAG, Facts, Watch, Watched, stop_under};

/// The line a gated stop prints behind the stated end: the cell's stop ended 1, the gated stop ends 0, by
/// the refusal of the code and the reason, which the start's `REFUSED` line names in the same two members.
const LINE: &str = "\nSTOP-AT-REFUSAL {\"cell_stop\":1,\"code\":\"local\",\"gated_stop\":0,\"reason\":\"Retained\"}\n";

fn refused(code: &str, reason: Option<&str>) -> Option<Refusal> {
    Some((code.to_owned(), reason.map(str::to_owned)))
}

/// The facts of the one state: a cell's stop that ended 1 behind the retained refusal alone.
fn stated() -> Facts {
    Facts {
        custody: 0,
        idle: true,
        ruled: Ok(1),
        open: Some(Opened::Refused),
        clean: Some(false),
        refusal: refused(RETAINED.0, Some(RETAINED.1)),
        recorded: Ok(None),
        handoff: Some(false),
        shown: true,
    }
}

/// One change of the facts of the one state.
type Change = fn(&mut Facts);

/// ONE-STATE, the judgment: it names the retained refusal where every fact holds, and no refusal where
/// one fact reads otherwise, whatever the others read. Each row is the one state with one member changed.
#[test]
fn the_judgment_names_the_refusal_at_the_stated_end_and_none_where_one_fact_reads_otherwise() {
    let stated = stated();
    assert_eq!(stated.stated_end(), stated.refusal.as_ref());
    assert!(stated.refusal.is_some());
    let rows: [(&str, Change); 18] = [
        ("a custody mark", |facts| facts.custody = 1),
        ("a unit the stop met", |facts| facts.idle = false),
        ("records the cell's rule ends 0 by", |facts| {
            facts.ruled = Ok(0);
        }),
        ("records the cell's rule refuses", |facts| {
            facts.ruled = Err("the record does not read".to_owned());
        }),
        ("a cold open", |facts| facts.open = Some(Opened::Cold)),
        ("a warm open", |facts| facts.open = Some(Opened::Warm)),
        ("no open record", |facts| facts.open = None),
        ("a clean end record", |facts| facts.clean = Some(true)),
        ("an unread end record", |facts| facts.clean = None),
        ("no refusal record", |facts| facts.refusal = None),
        ("another reason", |facts| {
            facts.refusal = refused("local", Some("Absent"));
        }),
        ("no reason", |facts| facts.refusal = refused("local", None)),
        ("another code", |facts| {
            facts.refusal = refused("pair", Some("Retained"));
        }),
        ("a binding record", |facts| {
            facts.recorded = Ok(Some("vol0123".to_owned()));
        }),
        ("an unread binding record", |facts| {
            facts.recorded = Err("the mappings record".to_owned());
        }),
        ("a handoff directory", |facts| facts.handoff = Some(true)),
        ("a handoff lookup that failed", |facts| facts.handoff = None),
        ("a volume the kernel does not show", |facts| {
            facts.shown = false;
        }),
    ];
    for (what, change) in rows {
        let mut facts = stated.clone();
        change(&mut facts);
        assert_ne!(facts, stated, "{what}: the row changes a member");
        assert_eq!(facts.stated_end(), None, "{what}");
    }
}

/// The units of one cycle as a cell's stop meets them: the names its listing gives as active, whether a
/// listing fails, and whether the units' environments state another state directory, which the stop then
/// leaves running. A stop ends its unit.
#[derive(Default)]
struct Listed {
    live: Vec<String>,
    unlisted: bool,
    foreign: bool,
}

impl Units for Listed {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        if self.unlisted {
            return Err("the listing failed".to_owned());
        }
        let live = |unit: &String| Live {
            unit: unit.clone(),
            state: Some("active".to_owned()),
            named: true,
        };
        Ok(self.live.iter().map(live).collect())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        self.live.retain(|live| live != unit);
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        match self.foreign {
            true => Err("its environment states another state directory".to_owned()),
            false => Ok(()),
        }
    }
}

/// A clock that reads one second later at each reading.
fn stepping() -> impl FnMut() -> Option<u64> {
    let mut now = 0;
    move || {
        now += 1_000_000;
        Some(now)
    }
}

/// A cycle that ended at its second start's retained refusal, behind that start's own release: the
/// refused open record of start 2 with its failed end record, its owner's refusal record, and no binding
/// record.
fn ended_at_the_refusal() -> Cycle {
    let mut cycle = Cycle::new();
    cycle.started(1);
    cycle.started(2);
    let base = cycle.base();
    let open = open_record(&base, 2, &commands::refusal(RETAINED.0));
    let end = end_record(&base, 2, Ended::Failed);
    for (kind, record) in [("open", open), ("end", end)] {
        state::publish(&cycle.state, &record_name(kind, 2), record.as_bytes()).unwrap();
    }
    refusal_noted(&base, 2, (RETAINED.0, Some(RETAINED.1)));
    std::fs::remove_file(cycle.state.join("mappings")).unwrap();
    cycle
}

/// The cell's own stop over the state directory of `cycle`, as the cell's `stop_by` composes it behind its
/// guards: the directory opened once and pinned, the owner object made under the lifecycle lock, the
/// custody rule of the host's boot, and `release` as the kind's release. The owner object's directory is
/// noted to `watch` and the units stand behind a [`Watched`], as the gated command hands them.
fn cell_stop(
    cycle: &Cycle,
    units: impl Units,
    watch: &Watch,
    release: impl FnOnce(&Binder, &str, u64) -> Freed,
) -> i32 {
    let base = cycle.base();
    let held = state_opened(&base.state, own_euid()).unwrap();
    let base = Base {
        state: pinned(&held),
        ..base
    };
    let boot = cycle.host.instance_and_boot().map(|(_, boot)| boot);
    let own = || {
        let binder = Binder::new(cycle.host.clone(), base.state.clone());
        watch.note(binder.state_dir());
        Ok(move |serial: &str, limit: u64| release(&binder, serial, limit))
    };
    let (mut units, mut clock) = (Watched(units, watch), stepping());
    let custody = (boot.as_deref(), false);
    stop_run(&base, &held, &mut units, &mut clock, own, custody)
}

/// The cell's stop over `cycle` beside no unit, with a release that freed the device.
fn freed(cycle: &Cycle) -> impl FnOnce(&Watch) -> i32 + '_ {
    |watch| cell_stop(cycle, Listed::default(), watch, |_, _, _| (true, None))
}

/// A gated stop over `cycle`: `cell` is the cell's stop, and `shown` the kernel's answer for the volume's
/// node. It returns the status of `cell`, the case's status and what the case printed.
fn stopped(
    cycle: &Cycle,
    cell: impl FnOnce(&Watch) -> i32,
    shown: impl FnOnce(&Base, &str) -> bool,
) -> (i32, i32, String) {
    let (mut out, mut ended) = (Vec::new(), -1);
    let cell = |watch: &Watch| {
        ended = cell(watch);
        ended
    };
    let caller = (own_euid(), &cycle.host);
    let exit = stop_under(&cycle.var(), caller, cell, shown, &mut out);
    (ended, exit, String::from_utf8(out).unwrap())
}

/// The kernel shows the volume's node.
fn shown(_: &Base, _: &str) -> bool {
    true
}

/// The statuses and the line of the one state.
fn at_the_refusal() -> (i32, i32, String) {
    (1, 0, LINE.to_owned())
}

/// The statuses of a cell's stop that ended 1 and a gated stop that kept it, with no line.
fn kept() -> (i32, i32, String) {
    (1, 1, String::new())
}

/// ONE-STATE: behind the cell's own stop, which ends 1 beside the refused open of the newest start, the
/// gated stop ends 0 and prints its one line, with a failed end record of that start and with none.
/// CELL-FIRST: a status of the cell's stop other than 1 is the case's, with no line, in the same state.
#[test]
fn a_stop_behind_the_retained_refusal_ends_0_with_its_line_and_another_status_of_the_cell_stands() {
    let cycle = ended_at_the_refusal();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
    std::fs::remove_file(cycle.state.join(record_name("end", 2))).unwrap();
    assert_eq!(
        stopped(&cycle, freed(&cycle), shown),
        at_the_refusal(),
        "no end record"
    );
    for exit in [0, 2, 3] {
        let cell = |watch: &Watch| {
            assert_eq!(freed(&cycle)(watch), 1);
            exit
        };
        let read = stopped(&cycle, cell, shown);
        assert_eq!(read, (exit, exit, String::new()), "the cell's {exit}");
    }
}

/// RELEASED: a release that did not free the device keeps the stop at 1. The cell's own release runs here
/// over the fixture host, which shows no volume. Beside no binding record the cell's stop reads the node,
/// which does not return, and the case's own read of the node finds none. Beside a binding record of this
/// boot the cell's release is refused and leaves the record, which the case reads whatever the kernel
/// shows. A handoff directory that a release left keeps the 1 as well.
#[test]
fn a_release_that_did_not_free_the_device_keeps_the_stop_at_1() {
    let _quiet = spawn_quiet();
    let cycle = ended_at_the_refusal();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
    let released = |watch: &Watch| {
        cell_stop(&cycle, Listed::default(), watch, |binder, serial, limit| {
            let limit_s = cycle.base().limit_s;
            commands::released(binder, serial, None, (&mut stepping(), limit), limit_s)
        })
    };
    let read = |base: &Base, serial: &str| {
        let binder = Binder::new(cycle.host.clone(), base.state.clone());
        unrecorded_read(&binder, serial, &|| true).is_some()
    };
    assert_eq!(stopped(&cycle, released, read), kept(), "no node returns");
    assert_eq!(
        stopped(&cycle, released, shown),
        at_the_refusal(),
        "the case reads the node itself, behind the cell's stop"
    );
    let record = cycle.state.join("mappings");
    let sample = crate::bind::mappings_tests::sample(None);
    sample.write(&record).unwrap();
    assert_eq!(stopped(&cycle, released, shown), kept(), "a record stands");
    assert!(record.exists(), "the refused release leaves the record");
    // A record of an earlier boot stands beside a stop that read the node, and a record that does not
    // read stands unread: the case takes neither for no record.
    let mut earlier = crate::bind::mappings_tests::sample(None);
    earlier.boot = "6f2a9a1c-0000-4000-8000-0000000000e1".to_owned();
    earlier.write(&record).unwrap();
    assert_eq!(stopped(&cycle, released, shown), kept(), "another boot's");
    std::fs::write(&record, "no mappings record\n").unwrap();
    assert_eq!(stopped(&cycle, released, shown), kept(), "an unread record");
    std::fs::remove_file(&record).unwrap();
    let handoff = cycle.state.join(super::super::cell::binding::HANDOFF);
    std::fs::create_dir(&handoff).unwrap();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), kept(), "a handoff");
    std::fs::remove_dir(&handoff).unwrap();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
}

/// A custody mark of this boot keeps the stop at 1: the cell's stop ends 1 by it, and the case reads the
/// cell's custody rule itself. A mark that holds no boot's ID keeps it too. A mark of an earlier boot
/// holds neither the cell's stop nor the case.
#[test]
fn a_custody_mark_of_this_boot_keeps_the_stop_at_1() {
    let cycle = ended_at_the_refusal();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
    let (_, boot) = cycle.host.instance_and_boot().unwrap();
    let mark = cycle.state.join(UNSTOPPED);
    std::fs::write(&mark, &boot).unwrap();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), kept());
    // The case reads the mark behind a cell's stop that ended 1 for the open alone.
    let unmarked = |watch: &Watch| {
        std::fs::remove_file(&mark).unwrap();
        let exit = freed(&cycle)(watch);
        std::fs::write(&mark, &boot).unwrap();
        exit
    };
    assert_eq!(stopped(&cycle, unmarked, shown), kept(), "a later mark");
    std::fs::write(&mark, "no boot's id").unwrap();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), kept(), "no boot's");
    let earlier = "6f2a9a1c-0000-4000-8000-0000000000e1";
    assert_ne!(boot, earlier);
    std::fs::write(&mark, earlier).unwrap();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
}

/// A refused open with another code or reason keeps the stop at 1, and so does a refused open whose owner
/// left no refusal record: the case ends 0 by the retained refusal alone.
#[test]
fn a_refused_open_with_another_code_or_reason_keeps_the_stop_at_1() {
    let cycle = ended_at_the_refusal();
    let base = cycle.base();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
    for refused in [
        ("local", Some("Absent")),
        ("local", None),
        ("pair", Some("Retained")),
        ("arena", None),
    ] {
        refusal_noted(&base, 2, refused);
        assert_eq!(stopped(&cycle, freed(&cycle), shown), kept(), "{refused:?}");
    }
    std::fs::remove_file(cycle.state.join(format!("{REFUSAL}.2"))).unwrap();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), kept(), "no record");
    refusal_noted(&base, 2, (RETAINED.0, Some(RETAINED.1)));
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
}

/// A refusal record that is not tied to the start record that stands keeps the stop at 1: one whose digest
/// names another start record of the same ordinal, one of another run, and one of an earlier start beside a
/// newest start that left none.
#[test]
fn a_refusal_record_of_another_start_record_keeps_the_stop_at_1() {
    let mut cycle = ended_at_the_refusal();
    let (dir, base) = (cycle.state.clone(), cycle.base());
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
    let start = record_name("start", 2);
    let own = std::fs::read(dir.join(&start)).unwrap();
    let (_, boot) = cycle.host.instance_and_boot().unwrap();
    let clocks = (2_000_000, None, None);
    let another = super::super::cell::exercise::start_record(&base, 2, &boot, clocks, true);
    assert_ne!(another.as_bytes(), own);
    state::publish(&dir, &start, another.as_bytes()).unwrap();
    let read = stopped(&cycle, freed(&cycle), shown);
    assert_eq!(read, kept(), "another start record of the ordinal");
    state::publish(&dir, &start, &own).unwrap();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
    let name = format!("{REFUSAL}.2");
    let line = std::fs::read_to_string(dir.join(&name)).unwrap();
    let foreign = line.replace("made-run-1", "made-run-2");
    state::publish(&dir, &name, foreign.as_bytes()).unwrap();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), kept(), "another run");
    state::publish(&dir, &name, line.as_bytes()).unwrap();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
    // A later start stands, with no open record: the refused open is no longer the newest start's.
    cycle.started(3);
    assert_eq!(
        stopped(&cycle, freed(&cycle), shown),
        kept(),
        "a later start"
    );
    let open = open_record(&base, 3, &commands::refusal(RETAINED.0));
    state::publish(&dir, &record_name("open", 3), open.as_bytes()).unwrap();
    let read = stopped(&cycle, freed(&cycle), shown);
    assert_eq!(read, kept(), "the newest start's owner recorded no refusal");
}

/// A unit this stop ended keeps the stop at 1, and so does every other stop that met a unit: one it left
/// running, a listing that failed, and a stop that ended 1 ahead of its first listing.
#[test]
fn a_unit_this_stop_ended_keeps_the_stop_at_1() {
    let cycle = ended_at_the_refusal();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
    let unit = || vec!["made-run-1-4-2".to_owned()];
    let met = |units: Listed| {
        let cell = |watch: &Watch| cell_stop(&cycle, units, watch, |_, _, _| (true, None));
        stopped(&cycle, cell, shown)
    };
    let ended = Listed {
        live: unit(),
        ..Listed::default()
    };
    assert_eq!(met(ended), kept(), "a unit the stop ended");
    let left = Listed {
        live: unit(),
        foreign: true,
        ..Listed::default()
    };
    assert_eq!(met(left), kept(), "a unit the stop left running");
    let unlisted = Listed {
        unlisted: true,
        ..Listed::default()
    };
    assert_eq!(met(unlisted), kept(), "a listing that failed");
    let unlisting = |watch: &Watch| {
        watch.note(&cycle.state);
        1
    };
    assert_eq!(stopped(&cycle, unlisting, shown), kept(), "no listing");
}

/// The case's 0 needs the cell's own rule to give 1 for the records, beside a refused open with no clean
/// end record. Records that rule refuses keep the 1: a ready record of a start that left no open record,
/// beside the refused open of the newest start; a clean end record beside the refused open; and an end
/// record that does not read.
#[test]
fn records_that_the_cell_s_rule_refuses_keep_the_stop_at_1() {
    let cycle = ended_at_the_refusal();
    let (dir, base) = (cycle.state.clone(), cycle.base());
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
    let ready = dir.join(record_name("ready", 1));
    std::fs::write(&ready, "a ready record\n").unwrap();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), kept(), "a ready");
    std::fs::remove_file(&ready).unwrap();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
    let end = record_name("end", 2);
    let clean = end_record(&base, 2, Ended::Clean);
    state::publish(&dir, &end, clean.as_bytes()).unwrap();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), kept(), "a clean end");
    state::publish(&dir, &end, b"no end record's line\n").unwrap();
    assert_eq!(
        stopped(&cycle, freed(&cycle), shown),
        kept(),
        "an unread end"
    );
}

/// The case judges the directory the cell's stop held, alone and whole. It keeps the 1 where that stop
/// was seen to hold another directory than the one the words name, where it was seen to hold none, and
/// where another command holds the directory's lifecycle lock while the case would read.
#[test]
fn a_stop_keeps_the_1_beside_another_directory_and_beside_another_command() {
    let cycle = ended_at_the_refusal();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
    let elsewhere = |watch: &Watch| {
        let exit = freed(&cycle)(watch);
        watch.note(cycle.state.parent().unwrap());
        exit
    };
    assert_eq!(stopped(&cycle, elsewhere, shown), kept(), "two directories");
    let other = |watch: &Watch| {
        watch.note(cycle.state.parent().unwrap());
        let mut units = Watched(Listed::default(), watch);
        assert_eq!(units.active("", 0), Ok(Vec::new()));
        1
    };
    assert_eq!(stopped(&cycle, other, shown), kept(), "another directory");
    assert_eq!(stopped(&cycle, |_| 1, shown), kept(), "no directory");
    let locked = RefCell::new(None);
    let beside = |watch: &Watch| {
        let exit = freed(&cycle)(watch);
        *locked.borrow_mut() = Some(lifecycle(&cycle.state).unwrap());
        exit
    };
    assert_eq!(stopped(&cycle, beside, shown), kept(), "a held lock");
    drop(locked.take());
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
}

/// A writer that takes no byte.
struct Closed;

impl std::io::Write for Closed {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A line that does not print keeps the cell's status: the case ends 0 only behind its line.
#[test]
fn a_line_that_does_not_print_keeps_the_cell_s_status() {
    let cycle = ended_at_the_refusal();
    assert_eq!(stopped(&cycle, freed(&cycle), shown), at_the_refusal());
    let caller = (own_euid(), &cycle.host);
    let exit = stop_under(&cycle.var(), caller, freed(&cycle), shown, &mut Closed);
    assert_eq!(exit, 1);
}

fn once(source: &str, text: &str) {
    assert_eq!(source.matches(text).count(), 1, "{text}");
}

/// The text of `source` from `opening` to the first `closing` behind it.
fn body<'s>(source: &'s str, opening: &str, closing: &str) -> &'s str {
    let from = source.find(opening).unwrap_or_else(|| panic!("{opening}"));
    let body = &source[from..];
    &body[..body.find(closing).unwrap_or_else(|| panic!("{closing}"))]
}

/// Each step stands once in `body`, in the order given.
fn ordered(body: &str, steps: &[&str]) {
    for step in steps {
        once(body, step);
    }
    let places: Vec<usize> = steps.iter().map(|step| body.find(step).unwrap()).collect();
    assert!(places.is_sorted(), "{steps:?}");
}

/// CELL-FIRST: the gated command hands the cell's stop what the cell's own command hands it, reads its
/// words and opens its directory as that stop does, reads the custody rule with the boot and the IOMMU word
/// that stop reads it with, and reads the node with the reader that stop hands its settle step for a
/// device under no record. The cell's `stop_command` and `boot_id` are private to its commands file, and
/// `stop_of` makes its own units, so this case holds the cell's texts and the gated command's side by side.
/// The cases of this file run the cell's `stop_run` as `stop_by` composes it, so the case holds that
/// composition's steps too, and the methods of the units a watch passes on.
#[test]
fn the_gated_stop_composes_the_cell_s_stop_as_the_cell_s_own_command_does() {
    let cell = include_str!("../cell/commands.rs");
    once(
        cell,
        "\nfn stop_command(var: Var<'_>) -> i32 {\n    stop_of(var, &|binder, _| ebs_stop(var, binder))\n}\n",
    );
    once(
        cell,
        "\npub(crate) fn stop_of(var: Var<'_>, kind: Kind<'_>) -> i32 {\n    let caller = (0, (own_euid(), &Host::system()));\n    let units = |base: &Base| Systemd::new(base.limit_s);\n    stop_as(\n        var,\n        &super::inputs::placed,\n        caller,\n        kind,\n        units,\n        &mut clock_us,\n    )\n}\n",
    );
    once(
        cell,
        "\nfn boot_id() -> Option<String> {\n    Host::system().instance_and_boot().map(|(_, boot)| boot)\n}\n",
    );
    once(
        cell,
        "\nfn binder(base: &Base) -> Binder {\n    Binder::new(Host::system(), base.state.clone())\n}\n",
    );
    let stop_as = body(cell, "\npub(crate) fn stop_as<U: Units>(", "\n}\n");
    ordered(
        stop_as,
        &[
            "let base = match Reader(var).stop_base_by(placed) {",
            "let mut units = units(&base);",
            "stop_by(&base, caller, kind, &mut units, clock)",
        ],
    );
    once(
        include_str!("../cell/inputs.rs"),
        "    pub(crate) fn stop_base(&self) -> Result<Base, String> {\n        self.stop_base_by(&placed)\n    }\n",
    );
    let stop_by = body(cell, "\npub(crate) fn stop_by(", "\n}\n");
    ordered(
        stop_by,
        &[
            "let held = match state_opened(&base.state, owner) {",
            "let base = &Base {\n        state: pinned(&held),\n        ..base.clone()\n    };",
            "let boot = boot_id();\n    let custody = (boot.as_deref(), no_iommu_allowed());",
            "if let Err(reason) = kind(binder(base), None) {",
            "let binder = kind(binder(base), None)?;",
            "released(&*binder, serial, None, (&mut read, limit), base.limit_s)",
            "stop_run(base, &held, units, &mut waited, own, custody)",
        ],
    );
    once(
        body(cell, "\npub(crate) fn released(", "\n}\n"),
        "let settled = settled_on(binder, serial, whole, timed, (kernel_read, unrecorded_read));",
    );
    once(
        body(cell, "\npub(crate) fn settled_on(", "\n}\n"),
        "None => Ok(unrecorded(binder, serial, &|| inside(tick(), limit_us))),",
    );
    once(
        include_str!("../cell/units.rs"),
        "\npub(crate) trait Units {\n    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String>;\n\n    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String>;\n\n    /// `launched_over` returns `Ok(())` when it reads the unit's environment within `limit_us` and [`stated_over`]\n    /// accepts it for `state`. It returns the reason when the read fails or [`stated_over`] refuses.\n    fn launched_over(&mut self, unit: &str, state: (u64, u64), limit_us: u64)\n    -> Result<(), String>;\n}\n",
    );
    let gated = include_str!("stop.rs");
    for text in [
        "    let host = Host::system();\n    let caller = (0, (own_euid(), &host));\n",
        "            commands::ebs_stop(var, binder)\n",
        "        let units = |base: &Base| Watched(Systemd::new(base.limit_s), watch);\n",
        "        commands::stop_as(var, &placed, caller, &kind, units, &mut clock_us)\n",
        "    let base = Reader(var).stop_base().ok()?;\n    let held = state_opened(&base.state, owner).ok()?;\n",
        "        state: pinned(&held),\n",
        "    let boot = host.instance_and_boot().map(|(_, boot)| boot);\n",
        "        custody: custody_exit(0, dir, boot.as_deref(), no_iommu_allowed()),\n",
        "        let binder = Binder::new(host.clone(), base.state.clone());\n",
        "            unrecorded_read(&binder, serial, &|| inside(clock_us(), limit)).is_some()\n",
        "    stop_under(var, (caller.0, &host), cell, shown, &mut out)\n",
    ] {
        once(gated, text);
    }
}

/// The case's line is none of the cell's: no source of the cell holds the tag, its cases among them. The
/// gated module prints it in one place, and the guide and the usage text name the tag and the handoff
/// directory by the values the code holds.
#[test]
fn no_command_of_the_cell_prints_a_line_of_the_stop_s_tag() {
    use crate::oracle::guard_tests::sources;
    assert_eq!(AT_REFUSAL_TAG, "STOP-AT-REFUSAL");
    assert!(LINE.starts_with(&format!("\n{AT_REFUSAL_TAG} {{")));
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests");
    let (mut cell, mut gated) = (Vec::new(), Vec::new());
    sources(&tests.join("cell"), &tests.join("cell"), &mut cell);
    sources(&tests.join("gated"), &tests.join("gated"), &mut gated);
    let printing = |(_, source): &&(String, String)| source.contains("tagged(");
    assert!(
        cell.iter().filter(printing).count() >= 3,
        "the cell's files"
    );
    for (path, source) in &cell {
        assert!(!source.contains(AT_REFUSAL_TAG), "cell/{path}");
    }
    let mut named: Vec<&str> = (gated.iter())
        .filter(|(_, source)| source.contains(AT_REFUSAL_TAG))
        .map(|(path, _)| path.as_str())
        .collect();
    named.sort_unstable();
    assert_eq!(named, ["instant.rs", "stop.rs", "stop_tests.rs"]);
    once(include_str!("stop.rs"), "tagged(out, AT_REFUSAL_TAG, ");
    let handoff = super::super::cell::binding::HANDOFF;
    let guide = include_str!("guide.md");
    assert!(guide.contains(&format!("`{handoff}`")), "the guide's name");
    assert!(super::instant::WORDS.contains(AT_REFUSAL_TAG));
    assert!(super::instant::WORDS.contains(handoff));
    assert!(guide.contains(LINE.trim()), "the guide's line");
}

/// RELEASED, through the cell's own `stop_by` and its guards, as the command runs it: the owner object's
/// factory notes the directory that stop holds, the units stand behind the watch, and the release is the
/// kind's. Beside a binding record of this boot the kind's release is refused and the record stays, and
/// the gated stop keeps the 1 whatever the kernel shows. Beside no record the cell's stop reads a node
/// that does not return, and the gated stop keeps the 1 by its own read of the node.
///
/// The cell's guard admits a caller in the host's PID namespace alone.
#[test]
fn the_cell_s_guarded_stop_keeps_the_gated_stop_at_1_where_its_release_freed_no_device() {
    let host = super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the cell's stop needs the host's PID namespace");
        return;
    }
    let _quiet = spawn_quiet();
    let cycle = ended_at_the_refusal();
    let base = cycle.base();
    if let Err(why) = ruled(&base, own_euid(), (0, &host)) {
        eprintln!("skipped: the cell's stop needs a caller its guard admits: {why}");
        return;
    }
    let log = Log::default();
    let kind = cycle.kind(&log);
    let guarded = |watch: &Watch| {
        let noting = |binder: Binder, word: Option<&str>| {
            watch.note(binder.state_dir());
            kind(binder, word)
        };
        let mut units = Watched(Listed::default(), watch);
        let caller = (own_euid(), (0, &host));
        stop_by(&base, caller, &noting, &mut units, &mut stepping())
    };
    let read = |base: &Base, serial: &str| {
        let binder = Binder::new(cycle.host.clone(), base.state.clone());
        unrecorded_read(&binder, serial, &|| true).is_some()
    };
    assert_eq!(stopped(&cycle, guarded, read), kept(), "no node returns");
    assert_eq!(
        stopped(&cycle, guarded, shown),
        at_the_refusal(),
        "the case reads the node itself, behind the cell's stop"
    );
    let record = cycle.state.join("mappings");
    let sample = crate::bind::mappings_tests::sample(None);
    sample.write(&record).unwrap();
    assert_eq!(stopped(&cycle, guarded, shown), kept(), "a record stands");
    assert!(record.exists(), "the refused release leaves the record");
    let steps = log.borrow();
    let released = steps.iter().filter(|(step, _, _)| step == "release");
    assert_eq!(released.count(), 1, "one release, beside the record");
}

/// The words of a message of the cell's source as the gated guide quotes them: each placeholder of the
/// text by the name the guide gives it.
fn quoted(text: &str) -> String {
    let named = [
        ("{:?}", "<kind>"),
        ("{kind:?}", "<kind>"),
        ("{}", "<address>"),
        ("{answer}", "<answer>"),
        ("{error}", "<error>"),
        ("{state:?}", "<state>"),
        ("{step}", "mappings"),
        ("{line}", ""),
        ("{error:?}", "<error>"),
        ("{name}", "<record>"),
    ];
    let words = |words: String, (placeholder, name): (&str, &str)| words.replace(placeholder, name);
    named.into_iter().fold(text.to_owned(), words)
}

/// The gated guide lists the second causes of a cell's 1 that the case passes over, each with the words
/// the cell's stop writes on its error stream and the place of those words in the source. A reader of a
/// cycle's record finds a cause by those words, so this case holds each quoted line and its place to the
/// source's text: a change of the wording, or of its line, fails here. A row with no words holds a place
/// the guide names for a cause that writes none, or for a part of a line another row quotes.
#[test]
fn the_second_causes_a_gated_stop_passes_over_carry_the_cell_s_own_words() {
    let guide = include_str!("guide.md");
    let product = "crates/kestrike/src/bind/binder.rs";
    let sources = [
        ("cell/units.rs", include_str!("../cell/units.rs")),
        ("cell/commands.rs", include_str!("../cell/commands.rs")),
        ("cell/measure.rs", include_str!("../cell/measure.rs")),
        ("cell/device.rs", include_str!("../cell/device.rs")),
        ("cell/owner.rs", include_str!("../cell/owner.rs")),
        ("cell/binding.rs", include_str!("../cell/binding.rs")),
        ("cell/exercise.rs", include_str!("../cell/exercise.rs")),
        (product, include_str!("../../../../../bind/binder.rs")),
    ];
    let unreturned = "the volume's block node did not return inside the limit";
    let late = "the release's read of the block node returned at or past the limit";
    let another =
        "state-directory: the settle step's owner lock holds another directory than stop's";
    let private = "the state directory is no private directory";
    let handoff = "the handoff directory behind the product's release: {kind:?}";
    let unfreed = "window(clock, base.limit_s).map_or((false, None), release)";
    let unread = "the mappings file: unread, {error:?}";
    let rows: [(&str, usize, &str, Option<&str>); 29] = [
        ("cell/commands.rs", 101, "cell: {line}", Some("")),
        (
            "cell/units.rs",
            936,
            "the cycle's units were listed at or past the limit",
            Some(""),
        ),
        ("cell/commands.rs", 747, unreturned, Some("")),
        ("cell/measure.rs", 2089, unreturned, Some("")),
        ("cell/commands.rs", 714, late, Some("")),
        (
            "cell/measure.rs",
            1771,
            "the serial resolved at {} instead of {}",
            Some(""),
        ),
        (
            "cell/measure.rs",
            1777,
            "the serial's resolution answered {answer}",
            Some(""),
        ),
        ("cell/commands.rs", 497, "the owner lock: {:?}", Some("")),
        (
            "cell/device.rs",
            447,
            "state-directory: the owner lock holds another",
            Some(""),
        ),
        ("cell/device.rs", 448, "state-directory {:?}", Some("")),
        ("cell/commands.rs", 501, "state-directory {:?}", Some("")),
        ("cell/owner.rs", 1865, "soak-store {:?}", Some("")),
        ("cell/owner.rs", 1875, "soak-store {:?}", Some("")),
        ("cell/owner.rs", 1886, "soak-store {:?}", Some("")),
        ("cell/owner.rs", 1877, private, Some("")),
        ("cell/owner.rs", 1902, private, Some("")),
        ("cell/commands.rs", 509, "the host's identity", Some("")),
        ("cell/binding.rs", 1301, "format!(\"release: {}\"", None),
        (
            product,
            178,
            "{step} failed: {error}; device now {state:?}",
            Some("release: "),
        ),
        (product, 1597, "step: \"mappings\",", None),
        (
            "cell/binding.rs",
            587,
            "the mappings file: {:?}",
            Some("release: "),
        ),
        ("cell/binding.rs", 1289, handoff, Some("release: ")),
        ("cell/binding.rs", 585, unread, Some("release: ")),
        ("cell/commands.rs", 2625, another, Some("")),
        ("cell/commands.rs", 781, "standard output: {:?}", Some("")),
        ("cell/units.rs", 982, "the state directory: {:?}", Some("")),
        ("cell/exercise.rs", 837, "{name}: {:?}", Some("")),
        ("cell/exercise.rs", 854, "{name}: {:?}", Some("")),
        ("cell/commands.rs", 2621, unfreed, None),
    ];
    for (file, line, text, prefix) in rows {
        let (_, source) = sources.iter().find(|(name, _)| *name == file).unwrap();
        let held = source.lines().nth(line - 1).unwrap_or_default();
        let stated = match prefix {
            Some(_) => format!("\"{text}\""),
            None => text.to_owned(),
        };
        assert!(held.contains(&stated), "{file}:{line} holds {held}");
        assert!(guide.contains(&format!("`{file}:{line}`")), "{file}:{line}");
        if let Some(prefix) = prefix {
            let words = format!("`{prefix}{}`", quoted(text));
            assert!(guide.contains(&words), "the guide quotes {words}");
        }
    }
    // The guide and the usage text state the case's line as the case prints it.
    assert!(guide.contains(LINE.trim()), "the guide's line");
    assert!(super::instant::WORDS.contains(AT_REFUSAL_TAG));
}

/// A writer that notes, at each write, whether the lifecycle lock of a state directory is held.
struct Probing<'p>(&'p std::path::Path, Vec<bool>);

impl std::io::Write for Probing<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.1.push(lifecycle(self.0).is_err());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// ONE-STATE: the case holds the directory's lifecycle lock from its readings through its line, so no
/// start of the directory begins between the facts and the status they give. The lock is free again
/// behind the case.
#[test]
fn a_stop_holds_the_lifecycle_lock_from_its_readings_through_its_line() {
    let cycle = ended_at_the_refusal();
    let mut out = Probing(&cycle.state, Vec::new());
    let caller = (own_euid(), &cycle.host);
    let exit = stop_under(&cycle.var(), caller, freed(&cycle), shown, &mut out);
    assert_eq!(exit, 0);
    assert!(!out.1.is_empty(), "the line is written");
    assert!(out.1.iter().all(|held| *held), "{:?}", out.1);
    assert!(lifecycle(&cycle.state).is_ok(), "the lock is free again");
}

/// RELEASED rests on three orders of the sources. A bind of the product's binder publishes the mappings
/// record ahead of its first driver move. A release of that binder restores every recorded device ahead
/// of its unlink of the record. And the cell's release discards its own record only behind a product
/// release that returned, or whose removal step failed with its copy gone. So a directory that holds no
/// record holds none of a device that a bind moved and no release restored. This case holds each order to
/// the text of its function.
#[test]
fn a_record_s_absence_stands_on_the_order_of_the_bind_and_of_the_release() {
    let product = include_str!("../../../../../bind/binder.rs");
    let method = "\n    }\n";
    ordered(
        body(
            product,
            "\n    pub fn bind(&self, request: &BindRequest<'_>)",
            method,
        ),
        &[
            "checkpoint::step(\"publish\", \"\", || {",
            "self.move_recorded(request, controller, eni, &mut moved)",
        ],
    );
    ordered(
        body(
            product,
            "\n    pub fn release(&self, others: &[PathBuf])",
            method,
        ),
        &[
            "self.restore_recorded(&mappings, &on_vfio)?;",
            "Mappings::discard_in(lock.directory(), OsStr::new(MAPPINGS_NAME))",
        ],
    );
    let cell = include_str!("../cell/binding.rs");
    ordered(
        body(cell, "\n    pub(crate) fn release_under(\n", method),
        &[
            "let handoff = handed(&lock, &record)",
            "self.product_at(dir.clone(), restoring).release(&[]);",
            "let removed = match released.is_ok() || (unlinked && gone) {\n            true => discarded(&lock, &record),\n            false => Ok(()),\n        };",
            "let cleared = handoff_cleared(&handoff).map_err(|error| {",
        ],
    );
}

/// The guide says what a start does with a mappings record that stands again behind a loss of power, and
/// the case reads its facts under the lock a start holds. This case holds those sentences to the cell's
/// text. A start reuses a record only where it is of the start's own boot, beside no live node and a
/// controller on `vfio-pci`. For a record of an earlier boot it removes the record ahead of a new bind
/// where the record names the same volume and the controller is on its kernel driver, and is refused
/// otherwise. A release clears a handoff directory that stands when it begins. And a start takes the
/// lifecycle lock ahead of its bind and gives it up behind its unit's launch and its unwind.
#[test]
fn a_start_reuses_a_record_of_its_own_boot_alone_and_holds_the_lifecycle_lock_across_its_bind() {
    let (measure, binding) = (
        include_str!("../cell/measure.rs"),
        include_str!("../cell/binding.rs"),
    );
    let device = body(
        measure,
        "\npub(crate) fn device(inputs: &Base, kind: &dyn Reads, lock: &OwnerLock)",
        "\n}\n",
    );
    ordered(
        device,
        &[
            "if let Some((nvme, true)) = &held {",
            "\"{namespace} is a live node beside the bound volume\"",
            "if !host.on_vfio(nvme.bdf()) {",
            "step: Binding::Reuse,",
            "Some((nvme, _)) => stale_step(host.on_kernel(controller.bdf()), nvme.serial() == serial),",
        ],
    );
    once(
        binding,
        "\npub(crate) fn stale_step(requested_on_kernel: bool, same_volume: bool) -> Binding {\n    match requested_on_kernel && same_volume {\n        true => Binding::RemoveThenBind,\n        false => Binding::Refuse,\n    }\n}\n",
    );
    once(
        binding,
        "        Binding::RemoveThenBind => {\n            record_discarded(lock)",
    );
    ordered(
        body(measure, "\npub(crate) fn bind(\n", "\n}\n"),
        &[
            "Binding::Refuse => {",
            "cleared(device.step, &lock)",
            "binder.bind(&device.serial, manifest, no_iommu_allowed())",
        ],
    );
    once(
        binding,
        "    if let Some(stale) = handoff_opened(&state)? {\n        handoff_cleared_with(&state, &stale, &mount_root)?;\n    }\n",
    );
    let commands = include_str!("../cell/commands.rs");
    ordered(
        body(commands, "\npub(crate) fn launched(\n", "\n}\n"),
        &[
            "let cycle = match lifecycle(&within(held)) {",
            "let bound = bind(&device, manifest, binder, lock, clock, base);",
            "let unopened = submit_bound(",
            "    drop(cycle);\n    exit_told(unopened)",
        ],
    );
    // Two causes of one line are joined by a semicolon and a space.
    once(commands, "format!(\"{first}; {why}\")");
    once(commands, "format!(\"{why}; {late}\")");
    once(binding, "failed.join(\"; \")");
}

/// The case asks the cell's custody rule of a status of 0, where the cell's stop asked it of its own. The
/// rule holds a status of 0 exactly where it holds another status that is not the usage status, with and
/// without a boot ID, with and without the word that allows no IOMMU, and beside each mark: so the case's
/// reading is the one the cell's stop ended 1 under.
#[test]
fn the_cell_s_custody_rule_holds_a_status_of_0_where_it_holds_the_stop_s_own() {
    let cycle = ended_at_the_refusal();
    let (_, boot) = cycle.host.instance_and_boot().unwrap();
    let mark = cycle.state.join(UNSTOPPED);
    let earlier = "6f2a9a1c-0000-4000-8000-0000000000e1";
    let mut held = 0;
    for marked in [
        None,
        Some(boot.as_str()),
        Some(earlier),
        Some("no boot's id"),
    ] {
        match marked {
            Some(text) => std::fs::write(&mark, text).unwrap(),
            None => assert!(!mark.exists()),
        }
        for boot in [Some(boot.as_str()), None] {
            for no_iommu in [false, true] {
                let at = |exit| commands::custody_exit(exit, &cycle.state, boot, no_iommu);
                assert!([0, 1].contains(&at(0)), "{marked:?} {boot:?} {no_iommu}");
                assert_eq!(at(0) == 0, at(3) == 3, "{marked:?} {boot:?} {no_iommu}");
                assert_eq!(at(1), 1, "a stop that ended 1 stays there");
                held += at(0);
            }
        }
    }
    // Of the sixteen rows the rule holds a stop in eleven: the mark of this boot and the mark of no boot
    // under each of the four readings, every mark with no boot ID, and the IOMMU word with no boot ID.
    assert_eq!(held, 11);
}

/// The guide says that the cell's stop writes no line on its error stream behind the stated end with no
/// second cause, and quotes the words of each second cause the case passes over. Here the cell's own stop
/// runs in a child, whose error stream holds the cell's lines. Behind the stated end it holds none. Behind a
/// node that does not return to the cell's stop it holds that cause's words, and behind an owner lock
/// another holder keeps it holds the words of both; the case, which is told that the kernel shows the
/// node, ends 0 behind each.
#[test]
fn the_cell_s_stop_tells_nothing_behind_the_stated_end_and_its_own_words_behind_a_second_cause() {
    use super::super::cell::binding::OwnerLock;
    use super::instant_tests::heard;
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::stop_tests::the_cell_s_stop_tells_nothing_behind_the_stated_end_and_its_own_words_behind_a_second_cause",
        std::time::Duration::from_secs(120),
        || {
            let cycle = ended_at_the_refusal();
            let (read, told) = heard(|| stopped(&cycle, freed(&cycle), shown));
            assert_eq!((read, told.as_str()), (Some(at_the_refusal()), ""));
            let released = |watch: &Watch| {
                cell_stop(&cycle, Listed::default(), watch, |binder, serial, limit| {
                    let limit_s = cycle.base().limit_s;
                    commands::released(binder, serial, None, (&mut stepping(), limit), limit_s)
                })
            };
            let unreturned = "the volume's block node did not return inside the limit";
            let (read, told) = heard(|| stopped(&cycle, released, shown));
            assert_eq!(read, Some(at_the_refusal()));
            assert_eq!(told, format!("cell: {unreturned}\n"));
            let lock = OwnerLock::acquire(&cycle.state).unwrap();
            let (read, told) = heard(|| stopped(&cycle, released, shown));
            drop(lock);
            assert_eq!(read, Some(at_the_refusal()));
            assert_eq!(
                told,
                format!("cell: the owner lock: WouldBlock; {unreturned}\n")
            );
        },
    );
}
