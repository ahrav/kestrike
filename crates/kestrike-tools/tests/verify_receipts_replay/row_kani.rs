//! The cases of the arm of the job `kani` that the whole command decides: the fixture of
//! [`super::row`] with that job in the workflow, and with the record, the lane's declaration and the
//! two Verus files beside it as this checkout holds them.
//!
//! No case holds a run that the lane's judge credits: that judge reads the crate's own sources and
//! an installation of Kani, which the fixture's package does not have. The arm's unit cases hold
//! the verdicts on a run and on a mutant.

use std::fs;
use std::path::Path;

use super::json::Value;
use super::pointer::REAL;
use super::row::{Case, GOOD, OTHER_REVISION, REFUSED, WORKFLOW, adopted, differing, edited};
use super::runner::{beneath, planted};

/// The row over the lane's record, and the row that selects the record's harness as a test.
pub(super) const ROW: &str = "e-the-ancestry-codec-admits-its-chains";
pub(super) const EXACT: &str = "e-selects-an-exact-harness-of-the-kani-lane";
pub(super) const RECORD: &str = "recovery-ancestry-codec-verified";
/// A record of the lane's other profile: the admission asks for one of each that the workflow credits.
const SCHEDULED: &str = "sealed-unit-spread-gather-verified";

/// The files that the admission reads for a record of the job.
const DECLARED: [&str; 3] = [
    "verification/kani/expected.json",
    "verification/verus/expected.json",
    "verification/verus/inventory.json",
];

/// The job of the workflow, with the gate behind it.
const JOB: &str = "  kani:
    timeout-minutes: 30
    steps:
      - name: Run the lane
        run: timeout --kill-after=30s 10m bash scripts/rust-lane.sh kani pr
      - name: Credit the lane
        if: always()
        run: bash scripts/tool.sh verify-receipts credit --job kani --module pr --receipt evidence/receipt.json --evidence evidence
      - name: Upload the evidence
        if: always()
        uses: actions/upload-artifact@v4
        with:
          if-no-files-found: error
  rust-gate:
    needs: [kani, workspace,";

/// The stand-in of the lane, behind the stand-in of the other lanes: a signal ends its shell where
/// its environment holds the workflow's values and none of the caller's in their place.
const SCRIPT: &str = r#"case "${1-}:${2-}" in
  kani:pr)
    [ "${STABLE-}:${NIGHTLY-}:${KANI-}" = 1.99.0:nightly-2026-07-27:0.68.0 ] || exit 1
    [ "$EVIDENCE" = "${PWD%/tree}/evidence" ] && [ -z "${KANI_JOBS-}${RUNNER_TEMP-}" ] || exit 1
    kill -KILL "$$" ;;
esac
"#;

/// `holds` says whether the row `id` is one of these cases'.
pub(super) fn holds(id: &str) -> bool {
    [ROW, EXACT].contains(&id)
}

/// `laid` changes the checkout under `top`, ahead of its commit, into one that runs the lane.
pub(super) fn laid(top: &Path) {
    let write = |path: &str, text: &str| planted(top, path, Value::String(text.into()));
    for path in DECLARED {
        let own = fs::read_to_string(Path::new(REAL).join(path));
        write(path, &own.expect("the checkout holds the file"));
    }
    adopted(top, &[RECORD, SCHEDULED]);
    edited(
        top,
        &[
            (WORKFLOW, "  rust-gate:\n    needs: [workspace,", JOB),
            (
                WORKFLOW,
                "\nenv:\n",
                "\nenv:\n  KANI: \"0.68.0\"\n  CARGO_BUILD_JOBS: \"4\"\n",
            ),
        ],
    );
    let script = "scripts/rust-lane.sh";
    let stands = fs::read_to_string(beneath(top, script, true)).expect("the lane script reads");
    write(script, &(stands + SCRIPT));
}

#[rustfmt::skip]
const CASES: &[Case] = &[
    Case { name: "a lane step of the Kani lane that a signal ends",
        shows: "a stopped run is no verdict: the hosted job's step runs under the workflow's toolchains and its release of Kani, and a signal that ended it is an interruption; exit 3",
        row: ROW, stored: false, exit: 3,
        said: "recovery-ancestry-codec-verified: kani interrupted: a signal ended the lane's step lane-0", leaves: "incomplete", ..GOOD },
    Case { name: "a row of the Kani lane over a stored run of another commit",
        shows: "one full commit: the commit that the lane recorded is not the head; exit 2 ahead of the receipt's reading",
        revision: Some(OTHER_REVISION),
        row: ROW, said: "its commit.txt holds \"0123456789abcdef0123456789abcdef01234567\\n\", and the judged commit is {head}", ..REFUSED },
    Case { name: "a row of the Kani lane that selects an exact harness",
        shows: "one interface a lane: the arm judges records alone, so a judge of the lane that selects exact tests is refused; exit 2",
        row: EXACT, said: "the judge selects exact tests, which the arm of the job kani does not judge", ..REFUSED },
];

#[test]
fn each_row_of_the_kani_lane_that_the_command_ends_itself_ends_as_it_states() {
    let differing = differing(CASES);
    assert!(differing.is_empty(), "{}", differing.join("\n"));
}
