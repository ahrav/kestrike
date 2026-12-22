//! The `tla/LossFence.tla` safety cases inherit `Loops` and `Settle` from `LossFence.cfg`.

use super::case::{Case, Settings, mutation, owned, pairs, violation};

pub(super) const TARGET: &str = "LossFence.tla";
#[rustfmt::skip]
pub(super) const LOSS_FENCE_ACTIONS: &[&str] = &["Look", "Witness", "Ahead", "Bare", "Post", "Bar", "Listed", "Detach",
                      "Send", "Reread", "Foreign", "Keep", "Flip", "Land", "Restart", "BRead", "BWrite", "BBack", "BAdmit",
                      "BLand", "Hold", "HoldBack", "Relist", "SpareLost", "Abandon", "Tick", "Leave"];
#[rustfmt::skip]
pub(super) const LOSS_FENCE_LIVE_ACTIONS: &[&str] = &["Look", "Witness", "Wait", "Ahead", "Bare", "Post", "Bar", "Listed", "Detach",
                           "Send", "Keep", "Flip", "Land", "Restart", "Elapse", "Age", "End", "Hold", "HoldBack",
                           "Relist", "Evidence", "SpareLost", "Abandon", "Tick", "Leave"];
#[rustfmt::skip]
pub(super) const LOSS_FENCE_LIVE: &[(&str, &str)] = &[("Loops", "{1}"), ("Settle", "0"), ("MaxTime", "0"), ("Binders", "0"),
                         ("Ends", "1"), ("Turns", "1"), ("Aheads", "1"), ("Alarms", "1"), ("Floor", "0")];
#[rustfmt::skip]
pub(super) const LOSS_FENCE_TURNING: &[(&str, &str)] = &[("Turns", "1")];
#[rustfmt::skip]
pub(super) const LOSS_FENCE_TURNING_ACTIONS: &[&str] = &["Look", "Witness", "Wait", "Ahead", "Bare", "Post", "Bar", "Listed",
                              "Detach", "Send", "Reread", "Foreign", "Keep", "Flip", "Land", "Restart", "BRead", "BWrite", "BBack",
                              "BAdmit", "BLand", "Hold", "HoldBack", "Relist", "Evidence", "SpareLost", "Abandon", "Tick",
                              "Leave"];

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

/// Each violation case names in `ends` the actions that can take its counterexample's last step,
/// and the temporal control expects a lasso.
#[rustfmt::skip]
pub(super) fn cases() -> Vec<Case> {
    let none = Settings::new();
    let live = pairs(LOSS_FENCE_LIVE);
    let turning = pairs(LOSS_FENCE_TURNING);
    let mut all = vec![
        loss_fence("loss-fence", &none, None),
        loss_fence("loss-fence-turning", &turning, Some(LOSS_FENCE_TURNING_ACTIONS)),
        Case { spec: "FairSpec".to_owned(), liveness: true, invariant: Some("TypeOK".to_owned()),
               extra: "PROPERTY AlarmAtBound\n".to_owned(), ..loss_fence("loss-fence-live", &live, Some(LOSS_FENCE_LIVE_ACTIONS)) },
    ];
    for (case, last) in [("LfNoFlip", "Land"), ("LfNoBoundFlip", "Land"), ("LfNoNextFlip", "Land")] {
        all.push(Case { extra: format!("INVARIANT {case}\n"), expected: violation(case), ends: owned(&[last]),
                        ..loss_fence(case, &none, Some(&[])) });
    }
    for (case, last) in [("LfNoLandOverRelisting", "Land"), ("LfNoStaleLanding", "Land"), ("LfNoHeldRefusal", "Detach"),
                         ("LfNoLandBehindListing", "Land"), ("LfNoLandBehindReturn", "Land"), ("LfNoHeldRequest", "Send"),
                         ("LfNoLandInsideHold", "Land"), ("LfNoHeldLaterRequest", "Send")] {
        all.push(Case { extra: format!("PROPERTY {case}\n"),
                        expected: format!("Error: Action property {case} is violated."), ends: owned(&[last]),
                        ..loss_fence(case, &none, Some(&[])) });
    }
    all.push(Case { invariant: Some("TypeOK".to_owned()), extra: "PROPERTY LfNoRestartedAlarm\n".to_owned(),
                    expected: "Error: Action property LfNoRestartedAlarm is violated.".to_owned(), ends: owned(&["Wait"]),
                    ..loss_fence("LfNoRestartedAlarm", &live, Some(&[])) });
    let write_back = ("       THEN /\\ bph' = \"back\"\n            /\\ ShardWritten(None)\n",
                      "       THEN /\\ bph' = \"back\"\n            /\\ UNCHANGED << cur, pkCur, bcur >>\n");
    let mutations: [Mutant<'_>; 13] = [
        ("binder-without-write-back", "FlipUnreachable", &["BLand", "Land"], write_back),
        ("binder-commits-beside-flip", "BinderOrFlip", &["Land"], write_back),
        ("detach-without-barrier", "FlipUnreachable", &["Land"],
         ("    /\\ \\/ /\\ Barred(l) /\\ Shown(l)\n", "    /\\ \\/ /\\ Unbarred /\\ Shown(l)\n")),
        ("origin-ignores-moved-version", "FlipBehindDetaches", &["Land"],
         ("IF moved THEN Max(origin[l], now + Floor) ELSE origin[l]]", "origin[l]]")),
        ("bar-hides-the-moved-version", "FlipBehindDetaches", &["Land"],
         ("                moved == held[l] /\\ ~cur[l]\n", "                moved == held[l] /\\ ~cur[l] /\\ ~due[l]\n")),
        ("fresh-fence-without-floor", "FlipBehindDetaches", &["Land"],
         ("Made(l) == IF held[l] THEN origin[l] ELSE Max(origin[l], now + Floor)", "Made(l) == origin[l]")),
        ("barrier-skips-receipt", "DetachUnheld", &["Detach"],
         ("BarReceipt(l) == cur[l] /\\ rcur[l] /\\ ~rheld", "BarReceipt(l) == cur[l]")),
        ("ahead-bars-only-a-held-fence", "FlipUnreachable", &["Land"],
         ("    /\\ Sighted(l, Owes(l), FALSE)\n    /\\ Closed(l, own[l]",
          "    /\\ Sighted(l, held[l] /\\ Owes(l), FALSE)\n    /\\ Closed(l, own[l]")),
        ("later-request-without-reread", "DetachUnheld", &["Reread"],
         ("    /\\ IF cur[l] /\\ rcur[l]\n       THEN /\\ pc' = [pc EXCEPT ![l] = \"send\"]\n",
          "    /\\ IF TRUE\n       THEN /\\ pc' = [pc EXCEPT ![l] = \"send\"]\n")),
        ("return-without-post-pass", "FlipUnreachable", &["Land"],
         ("          /\\ Sighted(l, Owes(l), FALSE)\n", "          /\\ Sighted(l, FALSE, FALSE)\n")),
        ("abandon-carries-the-fence", "FlipBehindDetaches", &["Land"], ("Carried(l) == {}", "Carried(l) == {l}")),
        ("abandon-without-its-writes", "FlipOfAttempt", &["Land"],
         ("       ELSE /\\ ShardWritten(Writer(l)) /\\ ReceiptWritten(Writer(l))\n",
          "       ELSE /\\ UNCHANGED << cur, pkCur, bcur, rcur >>\n")),
        ("flip-on-a-lost-host", "FlipOnLive", &["Land"],
         ("    /\\ att \\cup lst[l] = {} /\\ Settled(l) /\\ ~slost[l]\n", "    /\\ att \\cup lst[l] = {} /\\ Settled(l)\n")),
    ];
    for (name, invariant, last, (old, new)) in mutations {
        all.push(Case { invariant: Some(invariant.to_owned()), mutation: mutation(old, new), expected: violation(invariant),
                        ends: owned(last), ..loss_fence(name, &none, Some(&[])) });
    }
    let turned: [(&str, &str, &str, (&str, &str)); 2] = [
        ("origin-at-the-moved-survey", "FlipBehindDetaches", "Land",
         ("IF moved THEN Max(origin[l], now + Floor)", "IF moved THEN Max(origin[l], now)")),
        ("wait-without-barrier", "FlipUnreachable", "Land",
         ("    /\\ Sighted(l, Owes(l), TRUE)\n", "    /\\ Sighted(l, FALSE, TRUE)\n")),
    ];
    for (name, invariant, last, (old, new)) in turned {
        all.push(Case { invariant: Some(invariant.to_owned()), mutation: mutation(old, new), expected: violation(invariant),
                        ends: owned(&[last]), ..loss_fence(name, &turning, Some(&[])) });
    }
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
