//! The cases of the request identity and replay model.

use super::case::{Case, Settings, mutation, pairs, violation, with};

#[rustfmt::skip]
pub(super) const IDENTITY_ACTIONS: &[&str] = &["Admit", "Refuse", "End", "Unbind", "Release", "WrongOp", "Replay", "UnknownAnswer", "Tick",
                    "Replace", "UBegin", "URetry", "UReply", "UExpire", "UAbandon", "Stray",
                    "CAdmit", "CHand", "CReturn", "CReturnStale", "CClose", "CAttach"];

pub(super) fn identity(
    name: &str,
    settings: &[(String, String)],
    coverage: Option<&[&str]>,
) -> Case {
    Case {
        settings: settings.to_vec(),
        ..Case::new(
            name,
            "Identity.cfg",
            "IdentityMC",
            "Identity.tla",
            coverage.unwrap_or(IDENTITY_ACTIONS),
        )
    }
}

/// Owner identity cases set `Leases` to `0`; board cases set `Epochs` to `{1}` and `Upload` to `FALSE`.
#[rustfmt::skip]
pub(super) fn cases() -> Vec<Case> {
    let owner = pairs(&[("Leases", "0"), ("Cores", "{1}")]);
    let board = pairs(&[("Upload", "FALSE"), ("Epochs", "{1}"), ("Gens", "{1, 2, 3, 4}"), ("Linger", "0"), ("Table", "2")]);
    let one = with(&owner, &[("Epochs", "{1}")]);
    let peers = with(&one, &[("Peers", "{1, 2}"), ("Slots", "{1, 2}"), ("Share", "1")]);
    let two_peers = with(&one, &[("Peers", "{1, 2}"), ("Table", "1"), ("Share", "1"), ("Linger", "0")]);
    let slots = with(&one, &[("Slots", "{1, 2}"), ("Linger", "0")]);
    let share_one = with(&slots, &[("Share", "1")]);
    let gens = with(&one, &[("Gens", "{1, 2, 3}"), ("Linger", "0")]);
    let mismatch = with(&one, &[("Mismatch", "TRUE")]);
    let stale = with(&gens, &[("StaleData", "TRUE")]);
    let given = with(&one, &[("GiveUps", "1"), ("Linger", "0")]);
    let owner_actions: Vec<&str> = IDENTITY_ACTIONS.iter().copied().filter(|a| !a.starts_with('C')).chain(["Supersede", "Done"]).collect();
    let single: Vec<&str> = owner_actions.iter().copied().filter(|&a| a != "Replace").collect();
    let brief: Vec<&str> = single.iter().copied().filter(|&a| a != "Replay").collect();
    let board_actions = ["Admit", "End", "Release", "Tick", "CAdmit", "CHand", "CReturn", "CReturnStale", "CClose", "CAttach", "Done"];
    let mut all = vec![
        identity("identity", &owner, Some(&owner_actions)),
        identity("identity-given-up", &given, Some(&[&brief[..], &["GiveUp"]].concat())),
        identity("identity-two-peers", &two_peers, Some(&brief)),
        identity("identity-two-slots", &slots, Some(&brief)),
        identity("identity-share-of-one", &share_one, Some(&brief)),
        identity("identity-three-generations", &gens, Some(&brief)),
        identity("identity-mismatch", &mismatch, Some(&[&single[..], &["Conflict"]].concat())),
        identity("identity-stale-data", &stale, Some(&[&brief[..], &["Stale"]].concat())),
        identity("identity-board", &board, Some(&board_actions)),
    ];
    let caps = with(&one, &[("Peers", "{1, 2}"), ("Linger", "0"), ("PutCap", "1"), ("PeerPutCap", "1")]);
    let headroom = "INVARIANT Headroom\n";
    all.push(Case { extra: headroom.to_owned(), ..identity("identity-put-caps", &caps, Some(&brief)) });
    all.push(Case { extra: "INVARIANT Headroom\n".to_owned(), expected: violation("Headroom"),
                    ..identity("identity-put-cap-at-table", &with(&caps, &[("PutCap", "2")]), Some(&[])) });
    let share_caps = with(&slots, &[("PutCap", "1"), ("PeerPutCap", "1")]);
    let peer_caps = with(&slots, &[("Table", "3"), ("PutCap", "2"), ("PeerPutCap", "1")]);
    all.push(Case { extra: headroom.to_owned(), ..identity("identity-peer-put-cap", &peer_caps, Some(&brief)) });
    all.push(Case { extra: "INVARIANT Headroom\n".to_owned(), expected: violation("Headroom"),
                    ..identity("identity-peer-put-cap-at-share", &with(&peer_caps, &[("PeerPutCap", "2")]), Some(&[])) });
    let cap_room = with(&slots, &[("Upload", "FALSE"), ("Slots", "{1, 2, 3}"), ("Share", "3"), ("Table", "3"), ("PutCap", "3"), ("PeerPutCap", "1")]);
    all.push(Case { extra: "INVARIANT IdNoSharedPressure\n".to_owned(), ..identity("identity-cap-without-pressure", &cap_room, Some(&[])) });
    let violations: [(&str, &Settings); 22] = [
        ("IdNoRefusal", &owner), ("IdNoWrongOperation", &owner), ("IdNoConflict", &mismatch), ("IdNoUnknownAnswer", &owner),
        ("IdNoReplay", &owner), ("IdNoExpiredRetry", &owner), ("IdNoResolvedUnknown", &owner), ("IdNoRetainedUnknown", &owner),
        ("IdNoSharedPressure", &peers), ("IdNoReplacementDrain", &owner), ("IdNoStaleData", &stale),
        ("IdNoStaleRelease", &owner), ("IdNoUnbound", &owner), ("IdNoUnboundPut", &owner), ("IdNoReuseBesideUnbound", &gens),
        ("IdNoCappedPut", &caps), ("IdNoPeerCappedPut", &peer_caps), ("IdNoReservedGet", &share_caps),
        ("IdNoOrphan", &board), ("IdNoOldLeaseReturn", &board), ("IdNoSuperseded", &owner), ("IdNoSecondAdmission", &given),
    ];
    for (case, settings) in violations {
        all.push(Case { extra: format!("INVARIANT {case}\n"), expected: violation(case), ..identity(case, settings, Some(&[])) });
    }
    let mutations: [(&str, &Settings, &str, &str, &str); 22] = [
        ("admit-without-wire-id", &owner, "OneAdmission",
         "Fresh(p, s, g) == g > wire[p][s].mark /\\ wire[p][s].active = 0 /\\ g < Limit",
         "Fresh(p, s, g) == wire[p][s].active = 0 /\\ g < Limit"),
        ("admit-busy-slot", &owner, "OneBindingPerHandle",
         "Fresh(p, s, g) == g > wire[p][s].mark /\\ wire[p][s].active = 0 /\\ g < Limit",
         "Fresh(p, s, g) == g > wire[p][s].mark /\\ g < Limit"),
        ("admit-over-put-cap", &caps, "PutCaps",
         "Admissible(p, op) == Room(p) /\\ (op = \"GET\" \\/ (Cardinality(LivePuts) < PutCap /\\ Cardinality(HeldPuts(p)) < PeerPutCap))",
         "Admissible(p, op) == Room(p) /\\ (op = \"GET\" \\/ (Cardinality(LivePuts) <= PutCap /\\ Cardinality(HeldPuts(p)) < PeerPutCap))"),
        ("admit-over-peer-put-cap", &peer_caps, "PutCaps",
         "Admissible(p, op) == Room(p) /\\ (op = \"GET\" \\/ (Cardinality(LivePuts) < PutCap /\\ Cardinality(HeldPuts(p)) < PeerPutCap))",
         "Admissible(p, op) == Room(p) /\\ (op = \"GET\" \\/ (Cardinality(LivePuts) < PutCap /\\ Cardinality(HeldPuts(p)) <= PeerPutCap))"),
        ("replay-without-watermark", &owner, "ResultHasAdmission",
         "    /\\ Answers(f, w) /\\ f.kind = \"RETRY\" /\\ At(w, f.gen) /\\ Current(w, f.peer) /\\ counts.replays < 1\n",
         "    /\\ Answers(f, w) /\\ f.kind = \"RETRY\" /\\ Current(w, f.peer) /\\ counts.replays < 1\n"),
        ("replay-without-epoch", &owner, "ResultHasAdmission",
         "    /\\ f.kind \\in {\"RETRY\", \"RETRY2\"} /\\ f.op = \"PUT\" /\\ f.epoch = epoch[f.peer]\n",
         "    /\\ f.kind \\in {\"RETRY\", \"RETRY2\"} /\\ f.op = \"PUT\"\n"),
        ("result-after-replacement", &owner, "ResultHasAdmission",
         "        IF wire[p][s].mark = 0\n", "        IF FALSE\n"),
        ("admit-over-share", &share_one, "Capacity",
         "Room(p) == Cardinality(Held(p)) < Share /\\ Cardinality(Live) < Table",
         "Room(p) == Cardinality(Live) < Table"),
        ("release-without-table-generation", &owner, "ExactRelease",
         "    /\\ IF tg = tgen[h]\n", "    /\\ IF tg <= tgen[h]\n"),
        ("release-without-handle", &slots, "ExactBinding",
         "    /\\ (wire[p][s].active = h \\/ (table[h].unbound /\\ table[h].peer = p)) /\\ table[h].ended /\\ tg <= tgen[h]\n",
         "    /\\ (wire[p][s].active # 0 \\/ (table[h].unbound /\\ table[h].peer = p)) /\\ table[h].ended /\\ tg <= tgen[h]\n"),
        ("release-clears-successor", &gens, "OneBindingPerHandle",
         "            /\\ wire' = [wire EXCEPT ![p][s].active = IF @ = h THEN 0 ELSE @]\n",
         "            /\\ wire' = [wire EXCEPT ![p][s].active = 0]\n"),
        ("unbind-without-mark", &owner, "OneBindingPerHandle",
         "        /\\ table' = [table EXCEPT ![h].unbound = TRUE]\n",
         "        /\\ UNCHANGED table\n"),
        ("give-up-of-a-put", &given, "OneAdmission",
         "        /\\ table[h].op = \"GET\"\n        /\\ given[epoch[p]][p][s][table[h].gen] < GiveUps\n",
         "        /\\ given[epoch[p]][p][s][table[h].gen] < GiveUps\n"),
        ("give-up-ahead-of-the-end", &given, "OneBindingPerHandle",
         "    /\\ wire[p][s].active # 0 /\\ wire[p][s].row # NoRow /\\ table[wire[p][s].active].ended\n",
         "    /\\ wire[p][s].active # 0 /\\ wire[p][s].mark # 0\n"),
        ("supersede-keeps-binding", &owner, "OneBindingPerHandle",
         "        /\\ wire' = [wire EXCEPT ![p][s].active = 0] /\\ table' = [table EXCEPT ![h].ended = TRUE, ![h].unbound = TRUE]\n",
         "        /\\ UNCHANGED wire /\\ table' = [table EXCEPT ![h].ended = TRUE, ![h].unbound = TRUE]\n"),
        ("reply-without-peer", &two_peers, "PublishedNeedsResult",
         "/\\ f.peer = upload.peer /\\ f.slot = upload.slot /\\ f.gen = upload.gen /\\ f.epoch = upload.epoch",
         "/\\ f.slot = upload.slot /\\ f.gen = upload.gen /\\ f.epoch = upload.epoch"),
        ("replay-after-expiry", &owner, "NoExpiredReplay",
         "Current(w, p) == w.row # NoRow /\\ w.row.epoch = epoch[p] /\\ w.row.expires > clock",
         "Current(w, p) == w.row # NoRow /\\ w.row.epoch = epoch[p]"),
        ("reply-without-epoch", &owner, "PublishedNeedsResult",
         "/\\ f.peer = upload.peer /\\ f.slot = upload.slot /\\ f.gen = upload.gen /\\ f.epoch = upload.epoch",
         "/\\ f.peer = upload.peer /\\ f.slot = upload.slot /\\ f.gen = upload.gen"),
        ("replay-across-operations", &owner, "NoCrossedReplay",
         "/\\ ~(At(w, f.gen) /\\ Other(w, f.op)) /\\ ~(At(w, f.gen) /\\ w.active # 0 /\\ ~table[w.active].ended)",
         "/\\ ~(At(w, f.gen) /\\ w.active # 0 /\\ ~table[w.active].ended)"),
        ("reply-without-generation", &gens, "PublishedNeedsResult",
         "/\\ f.peer = upload.peer /\\ f.slot = upload.slot /\\ f.gen = upload.gen /\\ f.epoch = upload.epoch",
         "/\\ f.peer = upload.peer /\\ f.slot = upload.slot /\\ f.epoch = upload.epoch"),
        ("lease-without-core", &board, "OrphanConservation",
         "Credits(h) == leases[h].open /\\ leases[h].score = board.core /\\ leases[h].sgen = leases[h].gen",
         "Credits(h) == leases[h].open /\\ leases[h].sgen = leases[h].gen"),
        ("lease-without-generation", &board, "OrphanConservation",
         "Credits(h) == leases[h].open /\\ leases[h].score = board.core /\\ leases[h].sgen = leases[h].gen",
         "Credits(h) == leases[h].open /\\ leases[h].score = board.core"),
    ];
    for (name, settings, invariant, old, new) in mutations {
        all.push(Case { invariant: Some(invariant.to_owned()), mutation: mutation(old, new),
                        expected: violation(invariant), ..identity(name, settings, Some(&[])) });
    }
    all
}
