//! A run under the cell's mark of an unproven stop, and its end.
//!
//! - MARKED-WRITER: the mark stands in the locked directory from ahead of `fio-run` until the end of the volume's writers is proven, within the bounds of that proof which `left.rs` states, so a command of the kind or of the cell that is given this state directory binds no volume that fio can still write. `kestrike-bind` reads no mark. Where the mark cannot be written again at an unproven end, the run keeps its owner lock until it stands.
//! - LINES-ONLY-WHOLE: a run prints its lines only where both tools held, the limit did not pass, every row has its figure, and the run's own node and the mark left.

use serde_json::{Value, json};

use super::super::cell::binding;
use super::super::cell::measure::{
    Stopped as Custody, custody_begun, custody_ended, inside, mark_written, marked as mark_refused,
};
use super::super::cell::owner::FORM;
use super::super::cell::record::{Ended, LOAD_SOURCE};
use super::super::cell::state;
use super::super::cell::tools::Tools;
use super::super::io2::relay::clipped;
use super::conversion::under_targets;
use super::notes::{
    FIO_LEFT_NOTE, LIMIT_NOTE, MOVED_NOTE, UNNAMED_NOTE, UNOWNED_NOTE, UNPROVEN, UNSTOPPED_NOTE,
    UNWRITTEN_NOTE,
};
use super::own_node::{OWN_NODE, OwnNode};
use super::raw::{Collected, Raw, Stopped, Writer, node_removed};

/// The entry of the state directory that marks an unproven stop.
const MARK: &str = "cell-unstopped";

/// What `RECORD` states of a run beside its inputs and its tool runs.
pub(super) struct Stated<'s> {
    pub(super) executable_sha256: &'s str,
    pub(super) serial: &'s str,
    pub(super) rate: u64,
    pub(super) load_start: Option<String>,
    /// The host's class, as [`host_class`](super::node::host_class) reads it.
    pub(super) host_class: Option<String>,
    /// The bytes of the whole volume.
    pub(super) length: u64,
    /// [`Raw::wall`]'s reading at the run's begin.
    pub(super) wall_start_us: Option<u64>,
    /// The depth of the two raw rates, as [`raw_depth`](super::admission::raw_depth) states it.
    pub(super) raw_depth: &'s Value,
}

/// What becomes of the mark behind the two tool runs: `Ok(None)` where it left, `Ok(Some(_))` with what `RECORD` states of one that stays or could not be written again, and `Err` where its removal at a proven end did not complete, so the entry may or may not stand.
type Lift<'l> = &'l dyn Fn(&Result<Collected, Stopped>) -> Result<Option<String>, String>;

/// Whether the end of the run's writer is proven by what the two tool runs left.
fn proven(collected: &Result<Collected, Stopped>) -> bool {
    match collected {
        Ok(_) => true,
        Err(stopped) => stopped.writer() == Writer::Ended,
    }
}

impl Raw<'_> {
    /// The members of `RECORD` that stand whatever the two tool runs give.
    fn record(&self, stated: &Stated<'_>) -> Value {
        let inputs = self.inputs;
        json!({
            "form": FORM,
            "run": inputs.run,
            "cycle": inputs.cycle,
            "kind": self.kind,
            "seed": inputs.seed,
            "class": inputs.class,
            "commit": inputs.commit,
            "executable_sha256": stated.executable_sha256,
            "tools_sha256": self.tools.as_ref().ok().map(Tools::sha256),
            "rustc": env!("KESTRIKE_RUSTC_VERSION"),
            "load_source": LOAD_SOURCE,
            "load_start": stated.load_start,
            "host": {"class": stated.host_class, "boot": self.boot},
            "wall_start_us": stated.wall_start_us,
            "workload_sha256": self.workload.sha256(),
            "working": {"requests_per_second": stated.rate},
            "device": {
                "node": inputs.device,
                "handed": inputs.state.join(OWN_NODE),
                "serial": stated.serial,
                "rdev": self.rdev,
                "length": stated.length,
            },
            "fio": {"path": self.fio, "sha256": self.fio_sha256},
            "warm": {"install_run": self.install_run},
        })
    }

    /// The run and whether the end of its writers is proven. Where it is not, the caller prints the end and calls [`mark_held`](Self::mark_held), with the lock held until both have ended.
    ///
    /// # Errors
    ///
    /// A refusal ahead of the first tool, by the variable it names: a mark of this boot, one that holds no boot's id, which is refused in every boot, or one that cannot be read; an entry at one of the four names that `fio-run` makes, or at the name that the mark's removal takes; the run's own node, where [`OwnNode::made_by`] gives none; and a mark that could not be installed, which the refusal says stays where its removal did not complete either, though it may or may not stand then. `fio-run` refuses such a name with an exit that is not told from a fio left running, so the names are looked up ahead of the mark.
    pub(super) fn run(
        &self,
        stated: &Stated<'_>,
        clock: &mut dyn FnMut() -> Option<u64>,
        load: &dyn Fn() -> Option<String>,
    ) -> Result<(Ended, bool), String> {
        mark_refused(&self.held(), self.boot)
            .map_err(|refused| format!("KESTRIKE_CELL_DEVICE: {refused}"))?;
        let [job, output, receipt] = self.names();
        let part = format!("{receipt}.part");
        for name in [&job, &output, &receipt, &part] {
            let stands = match std::fs::symlink_metadata(self.held().join(name)) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => format!("{:?}", error.kind()),
                Ok(_) => "it stands in the state directory, and fio-run takes new names".to_owned(),
            };
            return Err(format!("KESTRIKE_CELL_CYCLE: {name}: {stands}"));
        }
        self.aside_free()?;
        let state = (self.inputs.state.as_path(), self.sealing);
        // The node leaves with this value, also where the mark's install refuses the run.
        let node = OwnNode::made_by(self.make, state, self.owner, self.rdev)?;
        custody_begun(&self.held(), self.boot, true)
            .map_err(|refused| format!("KESTRIKE_CELL_DEVICE: {}", refused.why()))?;
        let collected = node_removed(self.collected(&node, clock), node);
        let proven = proven(&collected);
        Ok((
            self.finished(stated, collected, clock, load, &|collected| {
                self.lifted(collected)
            }),
            proven,
        ))
    }

    /// Refuses an entry at the name that the cell's removal of the mark renames it to, which replaces none: a run over one would write the volume and then keep its mark and print no line. The entry stays, since it can be a mark that another process took aside.
    fn aside_free(&self) -> Result<(), String> {
        let aside = format!("{MARK}.{}.aside", std::process::id());
        let stands = match std::fs::symlink_metadata(self.held().join(&aside)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => format!("{:?}", error.kind()),
            Ok(_) => "it stands in the state directory, and the removal of the run's mark takes that name".to_owned(),
        };
        Err(format!("KESTRIKE_CELL_STATE: {aside}: {stands}"))
    }

    /// Writes the mark again behind each `pause` until one of this boot stands. It does not return while the mark cannot be written, whatever the command's limit: the caller's lock is what keeps a bind off the volume until then.
    pub(super) fn mark_held(&self, pause: &mut dyn FnMut()) {
        let boot = self.boot;
        mark_written(&self.held(), || Some(boot.to_owned()), pause);
    }

    /// Lifts the mark at a proven end and writes it again at every other, as a [`Lift`] answers. The removal by hand is offered only for an entry that reads as the file this run lodged, and only where the state path is read to name the directory that holds it. Each is one look behind the mark's write.
    fn lifted(&self, collected: &Result<Collected, Stopped>) -> Result<Option<String>, String> {
        let stop = match proven(collected) {
            true => Custody::Clean,
            false => Custody::Unproven(UNPROVEN.to_owned()),
        };
        let ended = custody_ended(&self.held(), self.boot, true, Ok(((), stop)));
        let named = binding::state_held(self.sealing, &self.inputs.state).is_ok();
        match ended {
            Ok(((), Custody::Clean)) => Ok(None),
            Ok(((), Custody::Unproven(what))) if what == UNPROVEN => {
                let own = matches!(state::own(&self.held(), MARK), Ok(true));
                let note = match (own, named) {
                    (_, false) => MOVED_NOTE,
                    (true, true) => UNSTOPPED_NOTE,
                    (false, true) => UNOWNED_NOTE,
                };
                Ok(Some(note.to_owned()))
            }
            Ok(((), Custody::Unproven(what))) => {
                let path = if named { "" } else { UNNAMED_NOTE };
                Ok(Some(format!("{what}: {UNWRITTEN_NOTE}{path}")))
            }
            Ok(((), Custody::Unfinished(what))) => Err(what),
            // The cell refuses only an end it is handed as a refusal, and this run hands it none.
            Err(refused) => Ok(Some(format!(
                "{}: the run's mark is unread behind the run",
                refused.why()
            ))),
        }
    }

    /// The end from what the two tool runs left, with one reading of `clock` and of `load` behind them and what `lift` answers of the mark.
    fn finished(
        &self,
        stated: &Stated<'_>,
        collected: Result<Collected, Stopped>,
        clock: &mut dyn FnMut() -> Option<u64>,
        load: &dyn Fn() -> Option<String>,
        lift: Lift<'_>,
    ) -> Ended {
        let late = !inside(clock(), self.limit_us);
        let mark = lift(&collected);
        self.concluded(stated, collected, (late, load()), mark)
    }

    /// The end as it is printed. Where a condition of [LINES-ONLY-WHOLE](self) fails it holds no line, `RECORD` states what ended the run under `cut` and none of the judge's lines, and the exit is 1.
    fn concluded(
        &self,
        stated: &Stated<'_>,
        collected: Result<Collected, Stopped>,
        (late, load_end): (bool, Option<String>),
        mark: Result<Option<String>, String>,
    ) -> Ended {
        let mut record = self.record(stated);
        let fio_left = (collected.as_ref()).is_err_and(|stopped| stopped.writer() == Writer::Left);
        let unremoved = (mark.as_ref().err()).map(|kept| {
            format!(
                "{kept}: the removal of the run's mark at its proven end did not complete, and the entry may or may not stand"
            )
        });
        let stays = (mark.as_ref().ok()).and_then(Option::as_ref);
        let converted = match (&collected, late, &unremoved, stays) {
            (Err(stopped), _, _, _) => Err(stopped.why().to_owned()),
            (Ok(_), true, _, _) => Err("the limit passed behind the judge's run".to_owned()),
            (Ok(_), false, Some(unremoved), _) => Err(unremoved.clone()),
            (Ok(_), false, None, Some(note)) => Err(note.clone()),
            (Ok(collected), false, None, None) => under_targets(
                self.table,
                collected.lines(),
                self.kind,
                self.sums,
                self.install_run,
            ),
        };
        let unstopped = unremoved.or(mark.ok().flatten());
        let (measures, rates, cut) = match converted {
            Ok((lines, rates)) => (lines, Some(rates), None),
            Err(why) => (Vec::new(), None, Some(why)),
        };
        let raw = collected.as_ref().ok();
        let [job, output, receipt] = self.names();
        record["raw"] = json!({
            "job": job,
            "output": output,
            "receipt": receipt,
            "output_sha256": raw.map(Collected::output_sha256),
            "receipt_sha256": raw.map(Collected::receipt_sha256),
            "lines": raw.filter(|_| cut.is_none()).map(Collected::lines),
            "rates": rates,
            "depth": stated.raw_depth,
        });
        record["measures"] = measures.len().into();
        record["cut"] = json!(cut.as_deref().map(clipped));
        record["limit"] = json!(late.then_some(LIMIT_NOTE));
        record["fio_left"] = json!(fio_left.then_some(FIO_LEFT_NOTE));
        record["unstopped"] = json!(unstopped);
        record["load_end"] = json!(load_end);
        record["wall_end_us"] = json!((self.wall)());
        let exit = i32::from(cut.is_some());
        record["exit"] = exit.into();
        Ended {
            exit,
            measures,
            record,
        }
    }
}
