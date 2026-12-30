//! In `quint/tenure.qnt`, an owner holds one listing under judgment and adopts the next beside it. The gone mark of
//! an ended attach waits for both.
//!
//! Invariants:
//!
//! - Every recipe starts at the model's `reclaimInit`, where `h1` serves, the record names `h2` standby and the
//!   listing shows the three attaches, and ends the entry of `h3` first.
//! - The edit replaces one `def` that the model text contains once, and the case that carries it must end in a
//!   violation of the invariant its row names.

use std::sync::LazyLock;

use super::cases::{control, scheduled};
use super::*;
use crate::quint_check::{Case, Refusal, forms};

/// The run of a gone mark behind two held listings has twelve turns. The schedule records attaches and polls
/// without end, so the bound cuts the search: 30 turns leave eighteen behind that run.
pub const LIST_STEP: Schedule = Schedule {
    step: "listStep",
    settings: &[("BOUND", "30")],
};

pub const LIST_WITNESS: &str = "witnessTwoListingsHeld";

/// The wrong form: the gone mark asks the listing under judgment and leaves out the one held beside it.
pub const GONE_ASKS_THE_VIEW_ALONE: Replacement = (
    "def heldBeside(h: str): bool = st.listing.contains(h)",
    "def heldBeside(h: str): bool = false",
);

/// The entry of `h3` ends and loses its pair, its detach is requested, the owner's view goes out and its lister
/// adopts the next listing, and the detach completes: both held listings show `h3`.
const TWO_HELD: [&str; 8] = [
    "endRead(3)",
    "endWrite(3)",
    "reportPoll",
    "dropPair(3)",
    "detachRequest(3)",
    "readListing",
    "listAgain",
    "detachDone(3)",
];

const GONE_BEHIND_BOTH: &str = concat!(
    "rc.attaches.get(3).state == \"gone\" and not(retired.contains(\"v1\")) and rc.poller == \"\" ",
    "and st.listedBy == \"\" and kept.size() == 1",
);

pub static GONE_WAITS: LazyLock<Vec<String>> = LazyLock::new(|| {
    acts(
        &[
            &TWO_HELD[..],
            &["pollEntries", "viewNext", "pollEntries", "markGone(3)"],
        ]
        .concat(),
    )
});
/// The gone mark is written behind the first view and ahead of the second, whose listing still shows `h3`.
pub static GONE_AHEAD_OF_THE_HELD_LISTING: LazyLock<Vec<String>> = LazyLock::new(|| {
    acts(
        &[
            &TWO_HELD[..],
            &["pollEntries", "markGone(3)", "viewNext", "pollEntries"],
        ]
        .concat(),
    )
});

fn reclaim_safety() -> String {
    format!(
        "{RECLAIM_INIT}  val reclaimSafety = {}\n",
        RECLAIM_INVARIANTS.join(" and ")
    )
}

pub(super) fn held_cases() -> Result<Vec<Case>, Refusal> {
    let safety = declared(
        "tenure-list-safety",
        "reclaimSafety",
        Vec::new(),
        reclaim_safety(),
    );
    let mut reach = forms::reach("tenure", LIST_WITNESS)?.fields().clone();
    reach.extra = format!("{RECLAIM_INIT}{}", reach.extra);
    let run = declared(
        "tenure-run-goneWaitsForTheHeldListing",
        "runSafety",
        Vec::new(),
        format!(
            "{}  val runSafety = reclaimSafety and (turn == 8 implies {LIST_WITNESS}) and (turn == {} implies ({GONE_BEHIND_BOTH}))\n",
            reclaim_safety(),
            GONE_WAITS.len()
        ),
    );
    Ok(vec![
        Case::try_from(scheduled(safety, Some(LIST_STEP)))?,
        Case::try_from(scheduled(reach, Some(LIST_STEP)))?,
        Case::try_from(directed(run, &GONE_WAITS))?,
        control(
            "goneWaitsForTheHeldListing-gone-asks-the-view-alone",
            "EndedAttachNeverRetires",
            &GONE_AHEAD_OF_THE_HELD_LISTING,
            vec![edit(GONE_ASKS_THE_VIEW_ALONE)],
            RECLAIM_INIT.into(),
        )?,
    ])
}
