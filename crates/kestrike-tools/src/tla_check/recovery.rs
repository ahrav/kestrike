//! Each case of the recovery model checks `RecoveryMC` against a configuration generated from
//! `Recovery.cfg`.

use super::case::{Case, Settings, mutation, owned, pairs, violation};

#[rustfmt::skip]
pub(super) const RECOVERY_ACTIONS: &[&str] = &["Fill", "Exhaust", "Land", "Publish", "RequestExclude", "Exclude", "Ack",
                    "Observe", "Lose", "Unprotect", "LiveInvalidate", "FreshAck", "Crash",
                    "OldLand", "OldDrop", "Replay", "Recover", "Reuse", "Finished"];

pub(super) fn recovery(
    name: &str,
    settings: &[(String, String)],
    coverage: Option<&[&str]>,
) -> Case {
    Case {
        settings: settings.to_vec(),
        ..Case::new(
            name,
            "Recovery.cfg",
            "RecoveryMC",
            "Recovery.tla",
            coverage.unwrap_or(RECOVERY_ACTIONS),
        )
    }
}

/// `cases` returns positive cases for each configuration, witnesses for terminal states and for states
/// the invariants constrain, and the mutation cases.
#[rustfmt::skip]
pub(super) fn cases() -> Vec<Case> {
    let none = Settings::new();
    let replacement = pairs(&[("Replacement", "TRUE")]);
    let mut all = vec![
        recovery("recovery", &none, None),
        recovery("recovery-replacement", &replacement, None),
        recovery("recovery-fence", &pairs(&[("Fence", "TRUE")]), Some(&[RECOVERY_ACTIONS, &["PersistFence"]].concat())),
        recovery("recovery-two-invalidations", &pairs(&[("Cursors", "{0, 1, 2}")]), None),
    ];
    let violations: [(&str, &Settings); 20] = [
        ("NoRecovered", &none), ("NoWithheld", &none), ("NoExhausted", &none), ("NoVisibleSuccessor", &replacement),
        ("NoObservedExclusion", &none), ("NoLostAcknowledgment", &none), ("NoLiveBinding", &none),
        ("NoRecoveryPastFloor", &none), ("NoWithheldBelowFloor", &none), ("NoInvalidationWithheld", &none),
        ("NoReuse", &none), ("NoFullIssue", &none), ("NoRecoveredFill", &none), ("NoLateLanding", &none),
        ("NoReuseBesideOldWork", &none), ("NoExclusionAcrossCrash", &none), ("NoLiveInvalidation", &none),
        ("NoReleasedProtection", &none), ("NoRecoveredExhaustion", &none), ("NoReplayAboveFloor", &none),
    ];
    for (case, settings) in violations {
        all.push(Case { extra: format!("INVARIANT {case}\n"), expected: violation(case), ..recovery(case, settings, Some(&[])) });
    }
    let mutations: [(&str, &Settings, &str, &str, &str); 20] = [
        ("successor-before-exclusion", &replacement, "XBeforeV",
         "q.l = rec.l => Replacement /\\ q \\in excl", "q.l = rec.l => Replacement"),
        ("ack-before-exclusion", &none, "AckAfterX",
         "    /\\ rec \\in excl\n    /\\ obs' = [obs EXCEPT ![rec] = \"emitted\"]",
         "    /\\ obs' = [obs EXCEPT ![rec] = \"emitted\"]"),
        ("publish-without-evidence", &none, "AdmissionNeedsEvidence",
         "    /\\ rec \\notin per.roots\n    /\\ Durable(rec)\n", "    /\\ rec \\notin per.roots\n"),
        ("recover-below-floor", &none, "RecoveredNeedsReplay",
         "IF Covered /\\ Cardinality(Eligible(l)) = 1", "IF Cardinality(Eligible(l)) = 1"),
        ("recover-unpublished", &none, "AdmitAuthorized",
         "{rec \\in Admissible : /\\ rec.l = l", "{rec \\in Rec \\ excl : /\\ rec.l = l"),
        ("recover-unpublished-successor", &none, "XBeforeV",
         "{rec \\in Admissible : /\\ rec.l = l", "{rec \\in Rec \\ excl : /\\ rec.l = l"),
        ("recover-late-landing", &none, "AdmitAuthorized",
         "{rec \\in Admissible : /\\ rec.l = l",
         "{rec \\in Admissible \\cup (IF old.landed THEN Rec \\ excl ELSE {}) : /\\ rec.l = l"),
        ("recover-invalidated", &none, "ServeFresh",
         "/\\ \\A e \\in fresh.feed : e.r = rec => e.at > vol.replayed}", "/\\ TRUE}"),
        ("recover-unobserved-invalidated", &none, "ReplayHonored",
         "/\\ \\A e \\in fresh.feed : e.r = rec => e.at > vol.replayed}",
         "/\\ \\A e \\in fresh.feed : e.r = rec => e.at > vol.replayed \\/ e.at > fresh.floor}"),
        ("feed-trims-acknowledged", &none, "ServeFresh",
         "    /\\ fresh' = [fresh EXCEPT !.floor = c]",
         "    /\\ fresh' = [fresh EXCEPT !.floor = c, !.feed = {e \\in @ : e.at > c}]"),
        ("reuse-admissible-extent", &none, "ReuseTwoProofs",
         "Free(u) == /\\ \\A r \\in Admissible : ~Holds(u, r)", "Free(u) == /\\ TRUE"),
        ("issuer-forgets-at-crash", &none, "GenerationNeverReissued",
         "    /\\ done' = \"crashed\"\n    /\\ UNCHANGED <<per, ",
         "    /\\ done' = \"crashed\"\n    /\\ per' = [per EXCEPT !.next = 0]\n    /\\ UNCHANGED <<"),
        ("late-write-relabelled", &none, "LateWorkKeepsIdentity",
         "!.media[w.u] = w.r]\n    /\\ old' = [q",
         "!.media[w.u] = [w.r EXCEPT !.l = CHOOSE l \\in Labels : l # w.r.l]]\n    /\\ old' = [q"),
        ("reuse-beside-old-work", &none, "UnknownIneligible",
         "/\\ \\A w \\in Outstanding : w.u # u", "/\\ \\A w \\in vol.queue : w.u # u"),
        ("fill-beside-old-work", &none, "UnknownIneligible",
         "    /\\ per.next + 1 \\in Gens\n    /\\ Free(u)\n",
         concat!("    /\\ per.next + 1 \\in Gens\n",
         "    /\\ \\A rec \\in Admissible : ~Holds(u, rec)\n",
         "    /\\ \\A k \\in Labels : vol.index[k] # 0 => ~Holds(u, Bound(k))\n",
         "    /\\ u \\notin prot\n",
         "    /\\ \\A w \\in vol.queue : w.u # u\n")),
        ("crash-clears-exclusions", &none, "ExcludedStayOut",
         "    /\\ UNCHANGED <<per, obs, excl, fresh, prot, issued>>",
         "    /\\ excl' = {}\n    /\\ UNCHANGED <<per, obs, fresh, prot, issued>>"),
        ("live-invalidation-excludes", &none, "LiveAckIsNotExclusion",
         "    /\\ UNCHANGED <<per, old, obs, excl, prot, done>>",
         "    /\\ excl' = excl \\cup {Bound(l)}\n    /\\ UNCHANGED <<per, old, obs, prot, done>>"),
        ("live-invalidation-clears-other", &none, "LiveBindingFresh",
         "    /\\ vol' = [vol EXCEPT !.index[l] = 0]\n    /\\ fresh' = [fresh EXCEPT !.feed",
         "    /\\ vol' = [vol EXCEPT !.index[CHOOSE k \\in Labels : k # l] = 0]\n    /\\ fresh' = [fresh EXCEPT !.feed"),
        ("exhaust-early", &none, "ExhaustionIsTyped",
         "    /\\ per.next = Last\n    /\\ done' = \"Exhausted\"", "    /\\ done' = \"Exhausted\""),
        ("reuse-protected-extent", &none, "ProtectedUntilObserved",
         "           /\\ u \\notin prot\n", ""),
    ];
    for (name, settings, invariant, old, new) in mutations {
        all.push(Case { invariant: Some(invariant.to_owned()), mutation: mutation(old, new),
                        expected: violation(invariant), ..recovery(name, settings, Some(&[])) });
    }
    all.push(Case { invariant: Some("ExcludedStayOut".to_owned()),
                    mutation: mutation(concat!("    /\\ vol' = [vol EXCEPT !.index[rec.l] = IF @ = rec.g THEN 0 ELSE @]\n",
                             "    /\\ UNCHANGED <<per, old, obs, fresh, issued, done>>"),
                             "    /\\ UNCHANGED <<vol, per, old, obs, fresh, issued, done>>"),
                    expected: violation("ExcludedStayOut"), ends: owned(&["Exclude"]),
                    ..recovery("exclude-keeps-binding", &none, Some(&[])) });
    all
}
