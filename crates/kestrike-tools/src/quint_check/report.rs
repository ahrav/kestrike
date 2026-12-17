//! Report cases take their witnesses from the model's text, check ten directed runs and add the listed
//! mutants.

use super::dispatch::{Module, WitnessModel};
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "report";
const BOUND: &str = "7";

const ACCEPT: &str = r#"submitReport(0, 0, "Accept")"#;
const LATE: [&str; 6] = [
    ACCEPT,
    "timeout(0, 1)",
    "read(0, 1)",
    "post(0, true, true)",
    "poll(3)",
    "read(0, 1)",
];

#[rustfmt::skip]
const RUNS: [forms::Run; 10] = [
    (("lateTerminal", &LATE),
        concat!(r#"st.ev.res == "None" and st.timedOut == Set({slot: 0, gen: 1}) and st.abandoned == 0 and st.pending == 0 and "#,
                "ENTRIES.forall(e => st.entries.get(e) == {idle: true, snap: NOTOK})")),
    (("snapshotReuse",
        &[ACCEPT, "post(0, true, true)", "poll(3)", "read(0, 1)", r#"submitReport(1, 0, "Refuse")"#, "read(0, 1)"]),
        r#"st.ev.res == "None" and st.healthy == Set({slot: 0, gen: 1}) and st.pending == 0 and st.tick == 0"#),
    (("identityRefused",
        &[ACCEPT, r#"submitReport(1, 0, "Accept")"#, "post(1, true, false)", "post(0, false, true)", "poll(3)", "read(1, 1)"]),
        r#"st.ev.res == "None" and st.healthy == Set() and st.pending == 0 and st.free == [2, 1, 0]"#),
    (("shareLeft",
        &["submitData", "submitData", ACCEPT, r#"submitReport(1, 0, "Accept")"#, r#"submitReport(2, 0, "Accept")"#]),
        r#"st.ev.res == "TableFull" and st.free == [] and st.pending == 2 and st.spare == 1"#),
    (("quota",
        &[r#"submitReport(1, 2, "Accept")"#, r#"submitReport(2, 2, "Accept")"#, r#"submitReport(2, 0, "Accept")"#,
          r#"submitReport(3, 0, "Accept")"#]),
        r#"st.ev.res == "Accepted" and st.tick == 3 and st.pending == 2"#),
    (("stopAcrossCalls",
        &[ACCEPT, "submitData", "cancel(1, 1)", "timeout(0, 1)", r#"quiesce("Pending", 3)"#, r#"quiesce("Stopped", 1)"#,
          "poll(3)"]),
        concat!(r#"st.ev.out == [{slot: 1, gen: 1, kind: "Abandoned", status: "None", refused: false}] and st.free == [2, 0, 1] and "#,
                "st.pending == 0 and st.abandoned == 0 and st.spare == 2")),
    (("cancelThenTimeout",
        &[ACCEPT, "cancel(0, 1)", "timeout(0, 1)", "timeout(0, 1)", "post(0, true, true)", "poll(3)", "read(0, 1)"]),
        r#"st.ev.res == "None" and st.timedOut == Set({slot: 0, gen: 1}) and st.abandoned == 0 and st.pending == 0"#),
    (("dataBesideReport",
        &["submitData", r#"submitReport(0, 0, "Accept")"#, "timeout(0, 1)", "post(0, false, true)", "post(1, true, true)",
          "poll(1)", "poll(3)", "read(1, 1)"]),
        r#"st.ev.res == "Some" and st.spare == 2 and st.free == [2, 0, 1] and st.timedOut == Set()"#),
    (("unwoundStop",
        &[r#"submitReport(0, 0, "Unwind")"#, r#"submitReport(1, 0, "Accept")"#, r#"quiesce("Stopped", 3)"#]),
        concat!(r#"st.ev.out == [{slot: 0, gen: 1, kind: "Reservation", status: "None", refused: false}] and st.pending == 0 and "#,
                r#"st.ev.res == "DeviceStopped""#)),
    (("stopPastFreeSlot",
        &[ACCEPT, "submitData", "post(0, true, true)", "poll(3)", r#"quiesce("Stopped", 1)"#]),
        concat!(r#"st.ev.out == [{slot: 1, gen: 1, kind: "Quiesced", status: "None", refused: false}] and "#,
                r#"st.ev.res == "DeviceStopped" and st.free == [2, 0, 1] and st.spare == 2"#)),
];

/// Each mutant holds its case name, the invariant that rejects it, its recipe and its one mutation.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, &[&str], forms::Mutation); 5] = [
    ("report-mutant-late-terminal-publishes", "TimedOutEstablishesNothing", LATE.split_at(5).0,
        (r#"val earned = r.kind == "Report" and r.phase == "Accepted" and p.ok"#, r#"val earned = r.kind == "Report" and p.ok"#)),
    ("report-mutant-refused-identity-publishes", "SnapshotOnlyAfterHealthySuccess",
        &[ACCEPT, "post(0, true, false)", "poll(3)"],
        ("if (earned and p.valid) {slot: p.slot, gen: p.gen} else NOTOK", "if (earned) {slot: p.slot, gen: p.gen} else NOTOK")),
    ("report-mutant-refusal-keeps-buffer-lent", "ReserveRetained", &[r#"submitReport(0, 0, "Refuse")"#],
        ("result({...taken, recs: taken.recs.set(slot, {...EMPTY, gen: gen}),\n      entries: taken.entries.set(at, {idle: true, snap: NOTOK})}, \"Refused\")",
         r#"result({...taken, recs: taken.recs.set(slot, {...EMPTY, gen: gen})}, "Refused")"#)),
    ("report-mutant-data-ignores-share", "DataLeavesShare", &["submitData", "submitData"],
        (r#"else if (s.free.length() + s.pending <= SHARE) result(s, "TableFull")"#,
         r#"else if (s.free.length() == 0) result(s, "TableFull")"#)),
    ("report-mutant-quota-unchecked", "TickAdvances", &[r#"submitReport(1, 0, "Accept")"#, r#"submitReport(1, 0, "Accept")"#],
        (r#"else if (s.tick >= ordinal) result(s, "TickQuota")"#, r#"else if (false) result(s, "TickQuota")"#)),
];

fn cases(model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = forms::checked(
        FAMILY_NAME,
        forms::model_witnesses(FAMILY_NAME, model)?,
        &RUNS,
    )?;
    for (name, invariant, recipe, mutation) in MUTANTS {
        cases.push(forms::mutant(
            FAMILY_NAME,
            name.into(),
            invariant,
            &[recipe],
            mutation,
            None,
        )?);
    }
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: Some(WitnessModel {
            file: "report.qnt",
            bare_names: false,
        }),
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, grouped),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
