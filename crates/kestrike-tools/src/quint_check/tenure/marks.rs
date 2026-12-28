//! The cases check whether `takeoverStart` in `quint/tenure.qnt` submits a CAS that violates the attach-entry fence.

use super::cases::scheduled;
use super::*;
use crate::quint_check::{Case, Refusal};

const SENT_BEHIND_MARKS: &str = concat!(
    "  val TakeoverSentBehindMarks = ev.act == \"takeoverStart\" implies (procs.get(ev.id).phase != \"sent\"\n",
    "    or rc.attaches.keys().forall(i => rc.attaches.get(i).host == procs.get(ev.id).host\n",
    "      or rc.attaches.get(i).state == \"gone\"\n",
    "      or (rc.attaches.get(i).state == \"ended\" and rc.attaches.get(i).req == \"deposed\")))\n",
);

pub const FENCED_WITHOUT_MARK: Replacement = (
    "or (rc.attaches.get(newest(h)).state == \"ended\" and rc.attaches.get(newest(h)).req == \"deposed\"))",
    "or rc.attaches.get(newest(h)).state == \"ended\")",
);

pub(super) fn mark_cases() -> Result<Vec<Case>, Refusal> {
    let invariant = "TakeoverSentBehindMarks";
    let searched = declared(
        "tenure-takeover-TakeoverSentBehindMarks",
        invariant,
        Vec::new(),
        SENT_BEHIND_MARKS.into(),
    );
    let unmarked = declared(
        "tenure-mutant-reclaim-fenced-without-mark",
        invariant,
        vec![edit(FENCED_WITHOUT_MARK)],
        format!("{RECLAIM_INIT}{SENT_BEHIND_MARKS}"),
    );
    let recipe = [
        fence(&["h1"]),
        acts(&["fenceEnd(\"h3\")", "takeoverStart(\"h2\")"]),
    ]
    .concat();
    Ok(vec![
        Case::try_from(scheduled(searched, Some(TAKEOVER_STEP)))?,
        violated(directed(unmarked, &recipe), recipe.len() + 1)?,
    ])
}
