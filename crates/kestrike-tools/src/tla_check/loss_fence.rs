//! The `tla/LossFence.tla` safety cases inherit `Loops` and `Settle` from `LossFence.cfg`.

use super::case::{Case, Settings, mutation, owned, pairs, violation};

pub(super) const TARGET: &str = "LossFence.tla";
#[rustfmt::skip]
pub(super) const LOSS_FENCE_ACTIONS: &[&str] = &["Look", "Witness", "Ahead", "Bare", "Post", "Bar", "Listed", "Detach",
                      "Rebar", "Rewrite", "Send", "Reread", "Foreign", "Keep", "Flip", "Land", "Restart", "BRead", "BWrite", "BBack", "BAdmit",
                      "BLand", "Hold", "HoldBack", "Relist", "SpareLost", "Abandon", "Tick", "Leave"];
#[rustfmt::skip]
pub(super) const LOSS_FENCE_LIVE_ACTIONS: &[&str] = &["Look", "Witness", "Wait", "Ahead", "Bare", "Post", "Bar", "Listed", "Detach",
                           "Rebar", "Rewrite", "Send", "Keep", "Flip", "Land", "Restart", "Elapse", "Age", "End", "Hold", "HoldBack",
                           "Relist", "Evidence", "SpareLost", "Abandon", "Tick", "Leave"];
#[rustfmt::skip]
pub(super) const LOSS_FENCE_LIVE: &[(&str, &str)] = &[("Loops", "{l1}"), ("Settle", "0"), ("MaxTime", "0"), ("Binders", "0"),
                         ("Ends", "1"), ("Turns", "1"), ("Aheads", "1"), ("Alarms", "1"), ("Floor", "0")];
#[rustfmt::skip]
pub(super) const LOSS_FENCE_TURNING: &[(&str, &str)] = &[("Turns", "1")];
#[rustfmt::skip]
pub(super) const LOSS_FENCE_TURNING_ACTIONS: &[&str] = &["Look", "Witness", "Wait", "Ahead", "Bare", "Post", "Bar", "Listed",
                              "Detach", "Rebar", "Rewrite", "Send", "Reread", "Foreign", "Keep", "Flip", "Land", "Restart", "BRead", "BWrite", "BBack",
                              "BAdmit", "BLand", "Hold", "HoldBack", "Relist", "Evidence", "SpareLost", "Abandon", "Tick",
                              "Leave"];

#[rustfmt::skip]
pub(super) const LOSS_FENCE_STALLED: &[(&str, &str)] = &[("MaxRestarts", "0"), ("Abandons", "0"), ("Aheads", "0"), ("Stalls", "1")];
#[rustfmt::skip]
pub(super) const LOSS_FENCE_STALLED_ACTIONS: &[&str] = &["Look", "Witness", "Post", "Bar", "Listed", "Detach", "Rebar", "Rewrite",
                              "Send", "Reread", "Foreign", "Keep", "Flip", "Land", "BRead", "BWrite", "BBack", "BAdmit",
                              "BLand", "Hold", "HoldBack", "Relist", "Tick", "Leave"];
#[rustfmt::skip]
pub(super) const LOSS_FENCE_LATE: &[(&str, &str)] = &[("MaxTime", "4"), ("Binders", "0"), ("Abandons", "0"), ("Aheads", "0"),
                         ("Stalls", "1"), ("Lates", "1"), ("Pends", "1")];
#[rustfmt::skip]
pub(super) const LOSS_FENCE_LATE_ACTIONS: &[&str] = &["Look", "Witness", "Post", "Bar", "Listed", "Detach", "Rebar", "Rewrite",
                           "Send", "Keep", "Flip", "Land", "Restart", "Hold", "HoldBack", "Relist", "Tick", "Leave"];

type Mutant<'a> = (&'a str, &'a str, &'a [&'a str], (&'a str, &'a str));

pub(super) fn loss_fence(
    name: &str,
    settings: &[(String, String)],
    coverage: Option<&[&str]>,
) -> Case {
    Case {
        settings: settings.to_vec(),
        ..Case::new(
            name,
            "LossFence.cfg",
            "LossFenceMC",
            TARGET,
            coverage.unwrap_or(LOSS_FENCE_ACTIONS),
        )
    }
}

/// A case over both loops that checks no temporal property. It keeps the `SYMMETRY` statement of
/// `LossFence.cfg`, and `baseline` holds a control to a passing case of the same symmetry.
fn symmetric(name: &str, settings: &[(String, String)], coverage: Option<&[&str]>) -> Case {
    Case {
        symmetry: true,
        ..loss_fence(name, settings, coverage)
    }
}

/// Each violation case names in `ends` the actions that can take its counterexample's last step,
/// and the temporal control expects a lasso.
#[rustfmt::skip]
pub(super) fn cases() -> Vec<Case> {
    let none = Settings::new();
    let live = pairs(LOSS_FENCE_LIVE);
    let turning = pairs(LOSS_FENCE_TURNING);
    let stalled = pairs(LOSS_FENCE_STALLED);
    let late = pairs(LOSS_FENCE_LATE);
    let mut all = vec![
        symmetric("loss-fence", &none, None),
        symmetric("loss-fence-turning", &turning, Some(LOSS_FENCE_TURNING_ACTIONS)),
        Case { extra: "PROPERTY BatchEndsEntries\n".to_owned(),
               ..symmetric("loss-fence-stalled", &stalled, Some(LOSS_FENCE_STALLED_ACTIONS)) },
        Case { extra: "PROPERTY LfNoFlipBehindLateWitness\n".to_owned(),
               ..loss_fence("loss-fence-late", &late, Some(LOSS_FENCE_LATE_ACTIONS)) },
        Case { spec: "FairSpec".to_owned(), liveness: true, invariant: Some("TypeOK".to_owned()),
               extra: "PROPERTY AlarmAtBound\n".to_owned(), ..loss_fence("loss-fence-live", &live, Some(LOSS_FENCE_LIVE_ACTIONS)) },
    ];
    for (case, last) in [("LfNoFlip", "Land"), ("LfNoBoundFlip", "Land"), ("LfNoNextFlip", "Land")] {
        all.push(Case { extra: format!("INVARIANT {case}\n"), expected: violation(case), ends: owned(&[last]),
                        ..symmetric(case, &none, Some(&[])) });
    }
    for (case, last) in [("LfNoLandOverRelisting", "Land"), ("LfNoStaleLanding", "Land"), ("LfNoHeldRefusal", "Detach"),
                         ("LfNoLandBehindListing", "Land"), ("LfNoLandBehindReturn", "Land"), ("LfNoHeldRequest", "Send"),
                         ("LfNoLandInsideHold", "Land"), ("LfNoHeldLaterRequest", "Send")] {
        all.push(Case { extra: format!("PROPERTY {case}\n"),
                        expected: format!("Error: Action property {case} is violated."), ends: owned(&[last]),
                        ..symmetric(case, &none, Some(&[])) });
    }
    all.push(Case { invariant: Some("TypeOK".to_owned()), extra: "PROPERTY LfNoRestartedAlarm\n".to_owned(),
                    expected: "Error: Action property LfNoRestartedAlarm is violated.".to_owned(), ends: owned(&["Wait"]),
                    ..loss_fence("LfNoRestartedAlarm", &live, Some(&[])) });
    let write_back = ("       THEN /\\ bph' = \"back\"\n            /\\ Written(None)\n",
                      "       THEN /\\ bph' = \"back\"\n            /\\ UNCHANGED << cur, pkCur, bcur, seen, open >>\n");
    let mutations: [Mutant<'_>; 15] = [
        ("binder-without-write-back", "FlipUnreachable", &["BLand", "Land"], write_back),
        ("binder-commits-beside-flip", "BinderOrFlip", &["Land"], write_back),
        ("detach-without-barrier", "FlipUnreachable", &["Land"],
         ("    /\\ pc[l] = \"bar\" /\\ cur[l]\n    /\\ \\/ /\\ Barred(l)\n",
          "    /\\ pc[l] = \"bar\" /\\ cur[l]\n    /\\ \\/ /\\ Unbarred /\\ Shown(l)\n")),
        ("origin-ignores-moved-version", "FlipBehindDetaches", &["Land"],
         ("IF moved THEN Max(origin[l], At(l) + Floor) ELSE origin[l]]", "origin[l]]")),
        ("bar-hides-the-moved-version", "FlipBehindDetaches", &["Land"],
         ("                moved == held[l] /\\ ~cur[l]\n", "                moved == held[l] /\\ ~cur[l] /\\ ~due[l]\n")),
        ("first-listing-a-tick-later", "FlipBehindDetaches", &["Land"],
         ("dmax # None /\\ kept[l] < dmax + Settle]", "dmax # None /\\ kept[l] < dmax + 1 + Settle]")),
        ("fresh-fence-without-floor", "FlipBehindDetaches", &["Land"],
         ("Made(l) == IF held[l] THEN origin[l] ELSE Max(origin[l], At(l) + Floor)", "Made(l) == origin[l]")),
        ("barrier-skips-receipt", "DetachUnheld", &["Detach"],
         ("BarReceipt(l) == cur[l] /\\ rcur[l] /\\ ~rheld", "BarReceipt(l) == cur[l]")),
        ("ahead-bars-only-a-held-fence", "FlipUnreachable", &["Land"],
         ("Sighted(l, Owes(l), FALSE) /\\ Closed(l, alarm)", "Sighted(l, held[l] /\\ Owes(l), FALSE) /\\ Closed(l, alarm)")),
        ("later-request-without-reread", "DetachUnheld", &["Reread"],
         ("    /\\ IF cur[l] /\\ rcur[l]\n       THEN /\\ pc' = [pc EXCEPT ![l] = \"send\"]\n",
          "    /\\ IF TRUE\n       THEN /\\ pc' = [pc EXCEPT ![l] = \"send\"]\n")),
        ("return-without-post-pass", "FlipUnreachable", &["Land"],
         ("Sighted(l, Owes(l), FALSE) /\\ Ended(l, FALSE)", "Sighted(l, FALSE, FALSE) /\\ Ended(l, FALSE)")),
        ("hold-refusal-without-write", "FlipUnreachable", &["Land"],
         ("Owes(l) /\\ Refused(l) /\\ Rebarred(l)", "Owes(l) /\\ Refused(l) /\\ Over(l) /\\ Shown(l) /\\ Unbarred")),
        ("abandon-carries-the-fence", "FlipBehindDetaches", &["Land"], ("Carried(l) == {}", "Carried(l) == {l}")),
        ("abandon-without-its-writes", "FlipOfAttempt", &["Land"],
         ("       ELSE /\\ Written(Writer(l)) /\\ ReceiptWritten(Writer(l))\n",
          "       ELSE /\\ UNCHANGED << cur, pkCur, bcur, rcur, seen, open >>\n")),
        ("flip-on-a-lost-host", "FlipOnLive", &["Land"],
         ("    /\\ att \\cup lst[l] = {} /\\ Settled(l) /\\ ~slost[l]\n", "    /\\ att \\cup lst[l] = {} /\\ Settled(l)\n")),
    ];
    for (name, invariant, last, (old, new)) in mutations {
        all.push(Case { invariant: Some(invariant.to_owned()), mutation: mutation(old, new), expected: violation(invariant),
                        ends: owned(last), ..symmetric(name, &none, Some(&[])) });
    }
    let turned: [(&str, &str, &str, (&str, &str)); 2] = [
        ("origin-at-the-moved-survey", "FlipBehindDetaches", "Land",
         ("IF moved THEN Max(origin[l], At(l) + Floor)", "IF moved THEN Max(origin[l], At(l))")),
        ("wait-without-barrier", "FlipUnreachable", "Land",
         ("Sighted(l, Owes(l), TRUE) /\\ Ended(l, TRUE)", "Sighted(l, FALSE, TRUE) /\\ Ended(l, TRUE)")),
    ];
    for (name, invariant, last, (old, new)) in turned {
        all.push(Case { invariant: Some(invariant.to_owned()), mutation: mutation(old, new), expected: violation(invariant),
                        ends: owned(&[last]), ..symmetric(name, &turning, Some(&[])) });
    }
    all.push(Case { invariant: Some("FlipBehindDetaches".to_owned()),
                    mutation: mutation("Pending \\/ (Pends = 1 /\\ ~held[l]) THEN Pending ELSE None", "Pending THEN Pending ELSE None"),
                    expected: violation("FlipBehindDetaches"), ends: owned(&["Land"]),
                    ..loss_fence("fresh-fence-not-pending", &late, Some(&[])) });
    all.push(Case { invariant: Some("FlipUnreachable".to_owned()),
                    mutation: mutation("    /\\ ~cur[l]\n    /\\ Rebarred(l)\n",
                                       "    /\\ ~cur[l]\n    /\\ Over(l) /\\ Shown(l) /\\ Unbarred\n"),
                    expected: violation("FlipUnreachable"), ends: owned(&["Land"]),
                    ..symmetric("refusal-without-second-write", &stalled, Some(&[])) });
    all.push(Case { invariant: Some("TypeOK".to_owned()), extra: "PROPERTY BatchEndsEntries\n".to_owned(),
                    mutation: mutation("/\\ late' = [late EXCEPT ![l] = 0] /\\ bdcur' = FALSE\n",
                                       "/\\ late' = [late EXCEPT ![l] = 0] /\\ UNCHANGED bdcur\n"),
                    expected: "Error: Action property BatchEndsEntries is violated.".to_owned(), ends: owned(&["Detach"]),
                    ..symmetric("batch-without-its-end", &stalled, Some(&[])) });
    all.push(Case { spec: "FairSpec".to_owned(), liveness: true, invariant: Some("TypeOK".to_owned()),
                    extra: "PROPERTY AlarmAtBound\n".to_owned(),
                    mutation: mutation("    /\\ held' = [m \\in Loops |-> held[m] \\/ m = l]\n", "    /\\ held' = held\n"),
                    expected: "Error: Temporal property AlarmAtBound was violated.".to_owned(),
                    ..loss_fence("wait-without-restage", &live, Some(&[])) });
    all.push(Case { spec: "FairSpec".to_owned(), liveness: true, invariant: Some("TypeOK".to_owned()),
                    extra: "PROPERTY AlarmAtBound\n".to_owned(),
                    mutation: mutation("StageAlarm(l) == spast[l]", "StageAlarm(l) == FALSE"),
                    expected: "Error: Temporal property AlarmAtBound was violated.".to_owned(),
                    ..loss_fence("ahead-without-stage-alarm", &live, Some(&[])) });
    all
}

#[cfg(test)]
#[path = "loss_fence_tests.rs"]
mod tests;
