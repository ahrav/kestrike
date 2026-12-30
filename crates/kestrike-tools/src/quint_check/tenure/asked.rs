//! In `quint/tenure.qnt`, the loop asks again for the attach of a named standby whose instance left the listing,
//! on the entry the record holds. The gone mark of that entry waits while the request is out.
//!
//! Invariants:
//!
//! - Every recipe starts at the model's `reclaimInit`, where `h1` serves, the record names `h2` standby and the
//!   listing shows the three attaches, and takes the instance of `h2` off the listing first.
//! - The edit replaces one `def` that the model text contains once, and the case that carries it must end in a
//!   violation of the invariant its row names.

use std::sync::LazyLock;

use super::cases::{control, scheduled};
use super::*;
use crate::quint_check::{Case, Refusal, forms};

/// The run of a gone mark behind a second attach request has fifteen turns. The schedule designates standbys and
/// polls without end, so the bound cuts the search: 18 turns leave three behind that run.
pub const ASK_STEP: Schedule = Schedule {
    step: "askStep",
    settings: &[("BOUND", "18")],
};

pub const ASK_WITNESS: &str = "witnessAskedBehindDetach";

/// The wrong form: the gone mark does not wait for an attach request that is out.
pub const GONE_DOES_NOT_WAIT: Replacement = (
    "def askedFor(i: int): bool = st.asked.contains(i)",
    "def askedFor(i: int): bool = false",
);

/// The instance of `h2` leaves the listing and the loop's second attach request for its entry stays out. The
/// record names `h3` standby, and the loop ends the entry of `h2`, the owner drops its pair, and the loop
/// detaches it.
const ASKED_AND_DETACHED: [&str; 9] = [
    "strayDetach(2)",
    "attachAgain(2, false)",
    r#"nameStandby("h3")"#,
    "endRead(2)",
    "endWrite(2)",
    "reportPoll",
    "dropPair(2)",
    "detachRequest(2)",
    "detachDone(2)",
];

const GONE_BEHIND_THE_REQUEST: &str = concat!(
    "rc.attaches.get(2).state == \"gone\" and not(retired.contains(\"v1\")) and st.asked == Set() ",
    "and listed.get(\"v1\") == Set(\"h1\", \"h3\") and kept.size() == 1 and rc.detaches.size() == 1",
);

pub static GONE_WAITS_FOR_THE_REQUEST: LazyLock<Vec<String>> = LazyLock::new(|| {
    let landed = [
        "askLands(2)",
        "detachAgain(2)",
        "detachDone(2)",
        "markGone(2)",
        "readListing",
        "pollEntries",
    ];
    acts(&[&ASKED_AND_DETACHED[..], &landed].concat())
});
/// The gone mark is written while the request is out, and the request lands behind it.
pub static GONE_AHEAD_OF_THE_REQUEST: LazyLock<Vec<String>> = LazyLock::new(|| {
    let landed = ["markGone(2)", "askLands(2)", "readListing", "pollEntries"];
    acts(&[&ASKED_AND_DETACHED[..], &landed].concat())
});

fn reclaim_safety() -> String {
    format!(
        "{RECLAIM_INIT}  val reclaimSafety = {}\n",
        RECLAIM_INVARIANTS.join(" and ")
    )
}

pub(super) fn asked_cases() -> Result<Vec<Case>, Refusal> {
    let safety = declared(
        "tenure-ask-safety",
        "reclaimSafety",
        Vec::new(),
        reclaim_safety(),
    );
    let mut reach = forms::reach("tenure", ASK_WITNESS)?.fields().clone();
    reach.extra = format!("{RECLAIM_INIT}{}", reach.extra);
    let run = declared(
        "tenure-run-goneWaitsForTheAttachAskedAgain",
        "runSafety",
        Vec::new(),
        format!(
            "{}  val runSafety = reclaimSafety and (turn == 9 implies {ASK_WITNESS}) and (turn == {} implies ({GONE_BEHIND_THE_REQUEST}))\n",
            reclaim_safety(),
            GONE_WAITS_FOR_THE_REQUEST.len()
        ),
    );
    Ok(vec![
        Case::try_from(scheduled(safety, Some(ASK_STEP)))?,
        Case::try_from(scheduled(reach, Some(ASK_STEP)))?,
        Case::try_from(directed(run, &GONE_WAITS_FOR_THE_REQUEST))?,
        control(
            "goneWaitsForTheAttachAskedAgain-gone-does-not-wait",
            "EndedAttachNeverRetires",
            &GONE_AHEAD_OF_THE_REQUEST,
            vec![edit(GONE_DOES_NOT_WAIT)],
            RECLAIM_INIT.into(),
        )?,
    ])
}
