//! The test runs the fixture writers against a POSIX `sh` script that stands in for `quint`. The script
//! answers each call with a committed trace stripped of what the writer adds, prints one line naming the
//! trace on standard output, and refuses a call whose arguments belong to another trace or that runs in a
//! directory other than `<output>/<name>/`.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use kestrike_tools::fixtures::Style;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::quint_check::forms::opening_end;

use crate::paths::tests::Scratch;
use crate::pre_push_checks::file_size::started;

pub(super) const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

struct Writer {
    tool: &'static str,
    style: Style,
    model: &'static str,
    fixtures: &'static str,
    directed: (&'static str, &'static str),
    seeded: Option<(&'static str, &'static str)>,
    /// The seed of every trace of a writer whose record holds none.
    seed: Option<&'static str>,
    count: usize,
    /// The directed traces in the order the writer runs them, then each seeded trace whose place the
    /// writer sets apart from its seed. The byte test orders the other seeded traces by seed. Every writer
    /// runs at least two directed traces first, and the cases that read `recipes[0]` and `recipes[1]` name
    /// those two.
    recipes: &'static [&'static str],
    extra: Option<Extra>,
}

enum Extra {
    Family(&'static [&'static str]),
    Read { deep: bool },
}

impl Writer {
    fn args(&self) -> &'static [&'static str] {
        match self.extra {
            Some(Extra::Family(args)) => args,
            Some(Extra::Read { deep: true }) => &["--deep"],
            Some(Extra::Read { deep: false }) | None => &[],
        }
    }

    fn step(&self) -> &'static str {
        match self.extra {
            Some(Extra::Read { deep: true }) => "walk",
            _ => "step",
        }
    }

    fn usage(&self) -> String {
        let (before, after) = match self.extra {
            Some(Extra::Family(_)) => (" --family {detect,route,restart}", ""),
            Some(Extra::Read { .. }) => ("", " [--deep]"),
            None => ("", ""),
        };
        format!(
            "usage: {} [-h] --quint QUINT{before} --output OUTPUT{after}",
            self.tool
        )
    }
}

/// Each `case.qnt` text is the case module of one directed and, where the writer writes one, one seeded trace
/// of the model.
const WRITERS: [Writer; 33] = [
    Writer {
        tool: "escrow_fixtures",
        style: Style::Format,
        count: 14,
        recipes: &[
            "an_exact_promise_succeeds_and_a_short_one_refuses",
            "a_claim_beside_a_promise_spares_the_promised_units",
            "two_builders_interleave_and_each_exit_refunds_once",
            "the_reserve_refuses_a_promise_of_exactly_the_allocatable_units",
            "every_exit_at_every_cut",
            "refusals_beside_promises_and_claims",
        ],
        model: "escrow",
        fixtures: "crates/kestrike/src/storage/builder_tests/escrow_replay_fixtures",
        directed: (
            "every_exit_at_every_cut",
            "module escrowCase {\n  import escrow(BOUND = 15, VOLUME = 316).* from \"./escrow\"\n  action recipe = \
             any {\n    all { Set(0).contains(turn), promise(1, 2) },\n    all { Set(1, 7).contains(turn), cancel(1) \
             },\n    all { Set(2).contains(turn), promise(2, 3) },\n    all { Set(3, 11).contains(turn), release(2) \
             },\n    all { Set(4, 12, 13, 14).contains(turn), service },\n    all { Set(5).contains(turn), \
             promise(1, 3) },\n    all { Set(6).contains(turn), place(1) },\n    all { Set(8).contains(turn), \
             promise(2, 2) },\n    all { Set(9, 10).contains(turn), place(2) },\n  }\n}\n",
        ),
        seeded: Some((
            "step_e56",
            "module escrowCase {\n  import escrow(BOUND = 12, VOLUME = 315).* from \"./escrow\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "gate_fixtures",
        style: Style::Format,
        count: 26,
        recipes: &[
            "passes",
            "busy_then_foreign_registrant",
            "acquire_conflict",
            "report_times_out",
            "register_conflict",
            "submit_refused",
            "device_gone",
            "foreign_holder",
            "other_type",
            "duplicate_own_record",
            "own_pair_not_holding",
            "withheld_bytes",
            "failed_report",
            "deposing_report",
            "expiry_under_the_register",
            "withdrawal_under_the_acquire",
            "close_under_the_report",
            "close_before_the_register",
        ],
        model: "gate",
        fixtures: "crates/kestrike/src/storage/volume/gate_replay_fixtures",
        directed: (
            "passes",
            "module gateCase {\n  import gate(BOUND = 7).* from \"./gate\"\n  action recipe = any {\n    all { Set(0, \
             2, 4, 6).contains(turn), tick(\"none\") },\n    all { Set(1).contains(turn), register(true) },\n    all { \
             Set(3).contains(turn), acquire(true) },\n    all { Set(5).contains(turn), report(\"sole\") },\n  }\n}\n",
        ),
        seeded: Some((
            "step_1221",
            "module gateCase {\n  import gate(BOUND = 12).* from \"./gate\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "marklog_fixtures",
        style: Style::Format,
        count: 12,
        recipes: &[
            "partly_landed",
            "whole_replacement",
            "out_of_key_order",
            "raise_after_whole",
            "crashes",
            "whole_then_in_place",
        ],
        model: "marklog",
        fixtures: "crates/kestrike/src/storage/marklog_replay_fixtures",
        directed: (
            "crashes",
            "module marklogCase {\n  import marklog(BOUND = 8).* from \"./marklog\"\n  action recipe = any {\n    all \
             { turn == 0, read(Set(2)) },\n    all { turn == 1, write(2) },\n    all { turn == 2, crash(Set(2), \
             Set()) },\n    all { turn == 3, crash(Set(2), Set(2)) },\n    all { turn == 4, write(2) },\n    all { \
             turn == 5, crash(Set(1, 2), Set(2)) },\n    all { turn == 6, read(Set(1, 2)) },\n    all { turn == 7, \
             read(Set(1, 2, 3)) },\n  }\n}\n",
        ),
        seeded: Some((
            "step_6b01",
            "module marklogCase {\n  import marklog(BOUND = 14).* from \"./marklog\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "grace_fixtures",
        style: Style::Record,
        count: 13,
        recipes: &[
            "readerBeforePass",
            "passBeforeReader",
            "releaseAfterUnpin",
            "terminalRefusesPins",
            "refusals",
            "keptCertificate",
            "closingRetirement",
        ],
        model: "grace",
        fixtures: "crates/kestrike/src/storage/grace_replay_fixtures",
        directed: (
            "releaseAfterUnpin",
            "module graceCase {\n  import grace(BOUND = 16).* from \"./grace\"\n  action recipe = any {\n    all { \
             Set(0).contains(turn), pin(0) },\n    all { Set(1).contains(turn), observe(0) },\n    all { \
             Set(2).contains(turn), remove },\n    all { Set(3).contains(turn), retire },\n    all { Set(4, \
             10).contains(turn), begin },\n    all { Set(5, 6, 11, 12).contains(turn), visit },\n    all { Set(7, \
             13).contains(turn), complete },\n    all { Set(8, 14).contains(turn), release },\n    all { \
             Set(9).contains(turn), unpin(0) },\n    all { Set(15).contains(turn), reuse },\n  }\n}\n",
        ),
        seeded: Some((
            "step_c",
            "module graceCase {\n  import grace(BOUND = 16).* from \"./grace\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "lookup_fixtures",
        style: Style::Record,
        count: 10,
        recipes: &[
            "replaceUnderLease",
            "removeThenReclaim",
            "expiryAndClose",
            "twoKeys",
        ],
        model: "lookup",
        fixtures: "crates/kestrike/src/storage/lookup_replay_fixtures",
        directed: (
            "twoKeys",
            "module lookupCase {\n  import lookup(BOUND = 13).* from \"./lookup\"\n  action recipe = any {\n    all { \
             Set(0, 9, 11).contains(turn), service },\n    all { Set(1, 2, 8).contains(turn), certify },\n    all { \
             Set(3).contains(turn), publish(0) },\n    all { Set(4).contains(turn), publish(1) },\n    all { \
             Set(5).contains(turn), lookup(1) },\n    all { Set(6).contains(turn), remove(0) },\n    all { \
             Set(7).contains(turn), remove(1) },\n    all { Set(10).contains(turn), drop(2) },\n    all { \
             Set(12).contains(turn), lookup(0) },\n  }\n}\n",
        ),
        seeded: Some((
            "step_c",
            "module lookupCase {\n  import lookup(BOUND = 16).* from \"./lookup\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "reclaim_fixtures",
        style: Style::Record,
        count: 11,
        recipes: &[
            "anchorLast",
            "rightLast",
            "pinnedReaderHolds",
            "reuse",
            "leases",
        ],
        model: "reclaim",
        fixtures: "crates/kestrike/src/storage/reclaim_replay_fixtures",
        directed: (
            "reuse",
            "module reclaimCase {\n  import reclaim(BOUND = 12).* from \"./reclaim\"\n  action recipe = any {\n    all \
             { Set(0, 6).contains(turn), unlease },\n    all { Set(1, 7).contains(turn), retire },\n    all { Set(2, \
             3, 8, 9).contains(turn), certify },\n    all { Set(4, 10).contains(turn), service },\n    all { Set(5, \
             11).contains(turn), republish },\n  }\n}\n",
        ),
        seeded: Some((
            "step_c",
            "module reclaimCase {\n  import reclaim(BOUND = 18).* from \"./reclaim\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "register_fixtures",
        style: Style::Record,
        count: 11,
        recipes: &[
            "closeRacesAnEntry",
            "leakedGuardBlocks",
            "limitAndReturn",
            "forgottenHandles",
            "leakedAcrossTheClose",
        ],
        model: "register",
        fixtures: "crates/kestrike/src/storage/register_replay_fixtures",
        directed: (
            "forgottenHandles",
            "module registerCase {\n  import register(BOUND = 8).* from \"./register\"\n  action recipe = any {\n    \
             all { Set(0, 1, 3, 7).contains(turn), register },\n    all { Set(2).contains(turn), forget(1) },\n    \
             all { Set(4).contains(turn), leak(0) },\n    all { Set(5).contains(turn), forget(0) },\n    all { \
             Set(6).contains(turn), close },\n  }\n}\n",
        ),
        seeded: Some((
            "step_c",
            "module registerCase {\n  import register(BOUND = 14).* from \"./register\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "burst_fixtures",
        style: Style::Record,
        count: 14,
        recipes: &[
            "uncertain_settles",
            "unproven_holds",
            "down",
            "lost_after_restart",
            "freed",
            "kept_unsettled",
            "lost_then_settled",
            "unsettled_kept",
            "unsettled_untaken",
            "cleanup",
        ],
        model: "burst",
        fixtures: "crates/kestrike/src/native/burst_tests/replay_fixtures",
        directed: (
            "down",
            "module burstCase {\n  import burst(BOUND = 7).* from \"./burst\"\n  action recipe = \
             any {\n    all { Set(0).contains(turn), send(2, 2, \"no\") },\n    all { \
             Set(1).contains(turn), reclaim(true, true, \"fail\", true) },\n    all { \
             Set(2).contains(turn), send(1, 1, \"no\") },\n    all { Set(3).contains(turn), \
             reclaim(true, true, \"ok\", true) },\n    all { Set(4, 6).contains(turn), complete \
             },\n    all { Set(5).contains(turn), close(true) },\n  }\n}\n",
        ),
        seeded: Some((
            "step_c",
            "module burstCase {\n  import burst(BOUND = 10).* from \"./burst\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "settle_fixtures",
        style: Style::FormatRecord,
        count: 9,
        recipes: &[
            "refused_order",
            "free_slot",
            "pressure",
            "replaced",
            "superseded",
            "step_5e771e",
            "step_a11ce",
            "step_ddba11",
            "step_7e57",
        ],
        model: "settle",
        fixtures: "crates/kestrike/src/net/settle_replay_fixtures",
        directed: (
            "free_slot",
            "module settleCase {\n  import settle(BOUND = 8).* from \"./settle\"\n  action recipe = \
             any {\n    all { turn == 0, settle(2, true) },\n    all { turn == 1, refuse(2) \
             },\n    all { turn == 2, refuse(1) },\n    all { turn == 3, route(2) },\n    all { \
             turn == 4, admit(3, 1) },\n    all { turn == 5, settle(2, true) },\n    all { turn == \
             6, end },\n    all { turn == 7, release(1) },\n  }\n}\n",
        ),
        seeded: Some((
            "step_ddba11",
            "module settleCase {\n  import settle(BOUND = 24).* from \"./settle\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "watchdog_fixtures",
        style: Style::Record,
        count: 11,
        recipes: &[
            "idle_then_full_deadline",
            "disarm_then_rearm",
            "partial_then_expiry",
            "three_episodes",
            "disarm_at_deadline",
        ],
        model: "watchdog",
        fixtures: "crates/kestrike/src/native/watchdog_tests/replay_fixtures",
        directed: (
            "three_episodes",
            "module watchdogCase {\n  import watchdog(BOUND = 10).* from \"./watchdog\"\n  action \
             recipe = any {\n    all { Set(0, 4, 8).contains(turn), rearm },\n    all { Set(1, \
             5).contains(turn), wake(1) },\n    all { Set(2, 6).contains(turn), disarm },\n    all \
             { Set(3).contains(turn), pass(3) },\n    all { Set(7, 9).contains(turn), wake(3) \
             },\n  }\n}\n",
        ),
        seeded: Some((
            "step_c",
            "module watchdogCase {\n  import watchdog(BOUND = 10).* from \"./watchdog\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "fill_fixtures",
        style: Style::Record,
        count: 9,
        recipes: &[
            "replacement",
            "exhausted",
            "full",
            "in_progress",
            "second_record",
        ],
        model: "fill",
        fixtures: "crates/kestrike/src/storage/fill_replay_fixtures",
        directed: (
            "second_record",
            "module fillCase {\n  import fill(BOUND = 5).* from \"./fill\"\n  action recipe = any \
             {\n    all { Set(0).contains(turn), begin(0) },\n    all { Set(1, 2, 4).contains(turn), \
             begin(1) },\n    all { Set(3).contains(turn), revoke(1) },\n  }\n}\n",
        ),
        seeded: Some((
            "step_d",
            "module fillCase {\n  import fill(BOUND = 8).* from \"./fill\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "put_fixtures",
        style: Style::Record,
        count: 19,
        recipes: &[
            "published",
            "out_of_order",
            "successor",
            "failed_header",
            "failed_payload",
            "cancel_draining",
            "cancel_authority",
            "conflict_ended",
            "conflict_draining",
            "revoked_at_data",
            "revoked_failed",
            "revoked_at_completion",
            "revoked_behind_base",
            "revoked_behind_base_failed",
            "revoked_ahead",
            "revoked_ahead_successor",
        ],
        model: "put",
        fixtures: "crates/kestrike/src/net/put_replay_fixtures",
        directed: (
            "cancel_authority",
            "module putCase {\n  import put(BOUND = 2).* from \"./put\"\n  action recipe = any {\n    \
             all { Set(0).contains(turn), begin },\n    all { Set(1).contains(turn), cancel },\n  \
             }\n}\n",
        ),
        seeded: Some((
            "step_b",
            "module putCase {\n  import put(BOUND = 10).* from \"./put\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "read_fixtures",
        style: Style::Record,
        count: 16,
        recipes: &[
            "complete",
            "ahead_first",
            "kept_merged",
            "cancel_two_out",
            "cancel_after_chunk",
            "failed_ahead",
            "failed_ahead_kept",
            "failed_current",
            "failed_last",
            "failed_ahead_last",
            "newest_first_tail",
            "one_at_a_time",
            "failed_first",
        ],
        extra: Some(Extra::Read { deep: false }),
        model: "read",
        fixtures: "crates/kestrike/src/storage/volume/read_replay_fixtures",
        directed: (
            "kept_merged",
            "module readCase {\n  import read(BOUND = 10, COMMANDS = 3, AHEAD = 1).* from \"./read\"\n  action \
             recipe = any {\n    all { Set(0).contains(turn), admit },\n    all { Set(1, 2, 3, 6, \
             8).contains(turn), grant },\n    all { Set(4).contains(turn), terminal(1, true) },\n    all { \
             Set(5).contains(turn), terminal(2, true) },\n    all { Set(7).contains(turn), terminal(3, true) \
             },\n    all { Set(9).contains(turn), cancel },\n  }\n}\n",
        ),
        seeded: Some((
            "step_b",
            "module readCase {\n  import read(BOUND = 10, COMMANDS = 3, AHEAD = 1).* from \"./read\"\n}\n",
        )),
        seed: None,
    },
    Writer {
        tool: "read_fixtures",
        style: Style::Record,
        count: 13,
        recipes: &[
            "complete",
            "handed_full",
            "cancel_full",
            "failed_ahead",
            "failed_current",
            "kept_merged",
            "one_at_a_time",
            "failed_last",
            "kept_failed_ahead",
            "walk_a",
            "walk_b",
            "walk_c",
            "walk_d",
        ],
        extra: Some(Extra::Read { deep: true }),
        model: "read",
        fixtures: "crates/kestrike/src/storage/sequence_replay_fixtures",
        directed: (
            "kept_merged",
            "module readCase {\n  import read(BOUND = 14, COMMANDS = 9, AHEAD = 7).* from \"./read\"\n  action \
             recipe = any {\n    all { Set(0).contains(turn), admit },\n    all { Set(1, 2, 3, 4, 5, 6, 7, 8, 9, \
             12).contains(turn), grant },\n    all { Set(10).contains(turn), terminal(2, true) },\n    all { \
             Set(11).contains(turn), terminal(1, true) },\n    all { Set(13).contains(turn), cancel },\n  }\n}\n",
        ),
        seeded: Some((
            "walk_c",
            "module readCase {\n  import read(BOUND = 24, COMMANDS = 9, AHEAD = 7).* from \"./read\"\n  action \
             walk = {\n    nondet k = 1.to(COMMANDS).oneOf()\n    nondet roll = 1.to(6).oneOf()\n    any {admit, \
             grant, terminal(k, roll > 1), all {turn >= 18, cancel}}\n  }\n}\n",
        )),
        seed: None,
    },
    Writer {
        tool: "binder_fixtures",
        style: Style::Recipe,
        count: 3,
        recipes: &["campaign", "lock_gap_prefix", "boot_change"],
        model: "binder",
        fixtures: "crates/kestrike/src/bind/replay_fixtures",
        directed: (
            "lock_gap_prefix",
            "module binderCase {\n  import binder(LOCK_GAP = false, COOPERATING = Set((0, 1), (1, 0))).* from \
             \"./binder\"\n  action recipe = all {\n    turn' = turn + 1,\n    any {\n      all { \
             Set(0).contains(turn), bindOwner(0, Set(0)) },\n      all { Set(1).contains(turn), bindPreflight(0, \
             true) },\n      all { Set(2).contains(turn), bindDeviceLock(0, 0) },\n      all { \
             Set(3).contains(turn), consultRecords(0) },\n      all { Set(4).contains(turn), bindOwner(1, Set(0)) \
             },\n      all { Set(5).contains(turn), bindPreflight(1, true) },\n      all { \
             Set(6).contains(turn), bindDeviceLock(1, 0) },\n    }\n  }\n}\n",
        ),
        seeded: None,
        seed: Some("0x915"),
        extra: None,
    },
    Writer {
        tool: "keyops_fixtures",
        style: Style::RecipeWithTraceCount,
        count: 8,
        recipes: &[
            "expiry", "replace", "revoke", "refuse", "abandon", "evict", "close", "shut",
        ],
        model: "keyops",
        fixtures: "crates/kestrike/src/storage/keyops_fixtures",
        directed: (
            "shut",
            concat!(
                "module keyopsCase {\n  import keyops(BOUND = 8, UNITS = 2).* from \"./keyops\"\n",
                "  action recipe = any {\n    all { Set(0).contains(turn), begin },\n",
                "    all { Set(1).contains(turn), reserve(1) },\n    all { Set(2).contains(turn), receive(1) },\n",
                "    all { Set(3).contains(turn), writeDone(0, true) },\n    all { Set(4).contains(turn), lookup },\n",
                "    all { Set(5).contains(turn), close },\n    all { Set(6).contains(turn), publish(1, 2) },\n",
                "    all { Set(7).contains(turn), closeService },\n  }\n}\n",
            ),
        ),
        seeded: None,
        seed: Some("0x1169"),
        extra: None,
    },
    Writer {
        tool: "detect_route_fixtures",
        style: KEPT,
        count: 2,
        recipes: &["incident", "gray"],
        model: "detect",
        fixtures: "crates/kestrike/src/failover/detect_route_fixtures",
        directed: (
            "gray",
            "module coreCase {\n  import detect(BOUND = 18).* from \"./detect\"\n  action recipe = any {\n    all \
             { Set(0).contains(turn), beat(1, 1, true) },\n    all { Set(1, 3, 5, 7, 9, 12, 14, \
             16).contains(turn), closeWindow(true, false) },\n    all { Set(2).contains(turn), beat(2, 1, \
             true) },\n    all { Set(4).contains(turn), beat(3, 1, true) },\n    all { Set(6).contains(turn), \
             beat(4, 1, true) },\n    all { Set(8, 11).contains(turn), beat(5, 1, true) },\n    all { \
             Set(10).contains(turn), closeWindow(false, false) },\n    all { Set(13).contains(turn), beat(6, \
             2, true) },\n    all { Set(15).contains(turn), beat(7, 3, true) },\n  }\n}\n",
        ),
        seeded: None,
        seed: Some("0x1169"),
        extra: Some(Extra::Family(&["--family", "detect"])),
    },
    Writer {
        tool: "detect_route_fixtures",
        style: KEPT,
        count: 2,
        recipes: &["conflict_ab", "conflict_ba"],
        model: "route",
        fixtures: "crates/kestrike/src/failover/detect_route_fixtures",
        directed: (
            "conflict_ba",
            "module coreCase {\n  import route(BOUND = 18).* from \"./route\"\n  action recipe = any {\n    all \
             { Set(0).contains(turn), receive({ g: 1, a: 2, x: 2, bound: true, dark: false }) },\n    all { \
             Set(1).contains(turn), receive({ g: 1, a: 2, x: 1, bound: true, dark: false }) },\n    all { Set(2, \
             5, 10, 12, 16).contains(turn), request },\n    all { Set(3).contains(turn), response({ g: 1, a: \
             2, x: 2, bound: true, dark: false }) },\n    all { Set(4).contains(turn), receive({ g: 1, a: 3, \
             x: 1, bound: false, dark: false }) },\n    all { Set(6).contains(turn), receive({ g: 1, a: 3, x: \
             1, bound: true, dark: false }) },\n    all { Set(7).contains(turn), response({ g: 1, a: 3, x: \
             1, bound: true, dark: false }) },\n    all { Set(8).contains(turn), receive({ g: 2, a: 1, x: 1, \
             bound: true, dark: true }) },\n    all { Set(9).contains(turn), receive({ g: 2, a: 1, x: 1, \
             bound: true, dark: false }) },\n    all { Set(11).contains(turn), receive({ g: 2, a: 3, x: 2, \
             bound: true, dark: false }) },\n    all { Set(13).contains(turn), receive({ g: 3, a: 1, x: 2, \
             bound: true, dark: true }) },\n    all { Set(14).contains(turn), receive({ g: 3, a: 2, x: 2, \
             bound: true, dark: false }) },\n    all { Set(15).contains(turn), receive({ g: 2, a: 3, x: 1, \
             bound: true, dark: false }) },\n  }\n}\n",
        ),
        seeded: None,
        seed: Some("0x1169"),
        extra: Some(Extra::Family(&["--family", "route"])),
    },
    Writer {
        tool: "detect_witness_fixtures",
        style: KEPT,
        count: 32,
        recipes: &[
            "Heartbeat",
            "Duplicate",
            "Silent",
            "Gray",
            "UnknownWindow",
            "AliveWindow",
            "Gap",
            "Probe",
            "Nominate",
            "Retracked",
            "Declared",
            "DeclaredAged",
            "DeclaredDemoted",
            "GrayPromoted",
            "DeclaredNominate",
            "GrayKindDeclaredVotes",
            "DeclaredKindGrayVotes",
            "SilentExitAcrossUnhealthy",
            "Bounds",
            "Dwell",
            "StaleSuspicion",
            "Time",
            "ProbeBound",
            "ObserverUnhealthy",
            "HolderGrace",
            "SelfSuspect",
            "Alive",
            "Unknown",
            "Quorum",
            "GrayNeedsSecondClass",
            "ClockUntrusted",
            "ExhaustedThenSilent",
        ],
        model: "detect",
        fixtures: "crates/kestrike/src/failover/detect_witness_fixtures",
        directed: (
            "ExhaustedThenSilent",
            "module coreCase {\n  import detect(BOUND = 5).* from \"./detect\"\n  action recipe = any {\n    all \
             { Set(0, 1, 2).contains(turn), closeWindow(true, true) },\n    all { Set(3).contains(turn), \
             closeWindow(true, false) },\n  }\n}\n",
        ),
        seeded: None,
        seed: Some("0x1169"),
        extra: None,
    },
    Writer {
        tool: "extent_fixtures",
        style: Style::Record,
        count: 10,
        recipes: &["bestFit", "fullIndexDrop", "fallback", "notHeld"],
        model: "extent",
        fixtures: "crates/kestrike/src/storage/extent/replay_fixtures",
        directed: (
            "fallback",
            "module extentCase {\n  import extent(BOUND = 15).* from \"./extent\"\n  action recipe = any {\n    \
             all { Set(0, 1, 2, 3, 4, 5, 10, 11, 12, 13).contains(turn), reserve(1) },\n    all { \
             Set(6).contains(turn), release(0, 1) },\n    all { Set(7).contains(turn), release(1, 1) },\n    \
             all { Set(8).contains(turn), release(3, 1) },\n    all { Set(9).contains(turn), release(4, 1) \
             },\n    all { Set(14).contains(turn), reserve(2) },\n  }\n}\n",
        ),
        seeded: Some((
            "step_c",
            "module extentCase {\n  import extent(BOUND = 24).* from \"./extent\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "pool_fixtures",
        style: Style::Record,
        count: 12,
        recipes: &[
            "heldThroughDrop",
            "olderIncarnation",
            "retire",
            "quarantine",
            "posting",
            "exhausted",
        ],
        model: "pool",
        fixtures: "crates/kestrike/src/storage/device/pool_replay_fixtures",
        directed: (
            "exhausted",
            "module poolCase {\n  import pool(BOUND = 14).* from \"./pool\"\n  action recipe = any {\n    all { \
             Set(0, 2).contains(turn), acquire },\n    all { Set(1, 3).contains(turn), post },\n    all { \
             Set(4).contains(turn), handoff(0) },\n    all { Set(5).contains(turn), ret(2, 0) },\n    all { \
             Set(6).contains(turn), ret(0, 1) },\n    all { Set(7, 8).contains(turn), ret(0, 0) },\n    all { \
             Set(9).contains(turn), complete(1) },\n    all { Set(10).contains(turn), store(1) },\n    all { \
             Set(11).contains(turn), restore(1) },\n    all { Set(12).contains(turn), view(1) },\n    all { \
             Set(13).contains(turn), drop(1) },\n  }\n}\n",
        ),
        seeded: Some((
            "step_c",
            "module poolCase {\n  import pool(BOUND = 16).* from \"./pool\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "visit_fixtures",
        style: Style::Record,
        count: 8,
        recipes: &[
            "three_extents",
            "right_held",
            "beside",
            "direct",
            "step_a",
            "step_b",
            "step_c",
            "step_d",
        ],
        model: "visit",
        fixtures: "crates/kestrike/src/storage/visit_replay_fixtures",
        directed: (
            "beside",
            "module visitCase {\n  import visit(BOUND = 17).* from \"./visit\"\n  action recipe = any {\n    all { \
             Set(0).contains(turn), publish(0, 3, true) },\n    all { Set(1).contains(turn), publish(1, 2, false) \
             },\n    all { Set(2).contains(turn), invalidate(0) },\n    all { Set(3, 13).contains(turn), certify \
             },\n    all { Set(4, 8, 9, 10, 12, 14, 15, 16).contains(turn), visit },\n    all { \
             Set(5).contains(turn), read },\n    all { Set(6).contains(turn), publish(0, 1, false) },\n    all { \
             Set(7).contains(turn), release },\n    all { Set(11).contains(turn), invalidate(1) },\n  }\n}\n",
        ),
        seeded: Some((
            "step_c",
            "module visitCase {\n  import visit(BOUND = 16).* from \"./visit\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "creation_fixtures",
        style: Style::Format,
        model: "creation",
        fixtures: "crates/kestrike/src/failover/creation_replay_fixtures",
        count: 26,
        recipes: &[
            "create_then_replay",
            "racing_creations",
            "attach_once",
            "racing_creations_of_one_record",
            "fenced_page_under_a_retry",
            "unknown_outcomes_and_retries",
            "held_create_after_the_winner",
            "volume_unknown_outcomes",
            "racing_attaches",
            "held_attach_lands",
        ],
        directed: (
            "create_then_replay",
            concat!(
                "module creationCase {\n  import creation(BOUND = 9).* from \"./creation\"\n  action recipe = any {\n",
                "    all { Set(0).contains(turn), begin(0, \"createShard\", 1) },\n",
                "    all { Set(1, 2, 3, 4).contains(turn), request(0) },\n",
                "    all { Set(5).contains(turn), begin(1, \"createShard\", 1) },\n",
                "    all { Set(6, 8).contains(turn), request(1) },\n",
                "    all { Set(7).contains(turn), begin(1, \"createShard\", 2) },\n  }\n}\n",
            ),
        ),
        seeded: Some((
            "step_2185",
            "module creationCase {\n  import creation(BOUND = 24).* from \"./creation\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "prefix_fixtures",
        style: Style::Record,
        count: 11,
        recipes: &[
            "slotsExhausted",
            "entriesAboveCap",
            "cxA2",
            "cxA2f",
            "confirmExact",
            "ceWarm",
            "ceE4",
            "unknownLands",
            "reusedBehindSuccess",
            "strayedKeepsTheQuarantine",
            "successUnderAStage",
        ],
        model: "prefix",
        fixtures: "crates/kestrike/src/storage/prefix_replay_fixtures",
        directed: (
            "ceWarm",
            concat!(
                "module prefixCase {\n  import prefix(BOUND = 4).* from \"./prefix\"\n",
                "  action recipe = any {\n    all { Set(0).contains(turn), capture(1) },\n",
                "    all { Set(1).contains(turn), applyId(1) },\n",
                "    all { Set(2).contains(turn), succeedId(1) },\n",
                "    all { Set(3).contains(turn), recover },\n  }\n}\n",
            ),
        ),
        seeded: None,
        seed: None,
        extra: None,
    },
    Writer {
        tool: "saturation_fixtures",
        style: Style::Record,
        count: 4,
        recipes: &["log", "slots", "settledByWrite", "stopped"],
        model: "saturation",
        fixtures: "crates/kestrike/src/storage/saturation_replay_fixtures",
        directed: (
            "settledByWrite",
            concat!(
                "module saturationCase {\n  import saturation(BOUND = 5).* from \"./saturation\"\n",
                "  action recipe = any {\n    all { Set(0).contains(turn), reserve(0) },\n",
                "    all { Set(1).contains(turn), writeUnit(0) },\n",
                "    all { Set(2).contains(turn), submit(0) },\n",
                "    all { Set(3).contains(turn), send(0) },\n",
                "    all { Set(4).contains(turn), settleByWrite },\n  }\n}\n",
            ),
        ),
        seeded: None,
        seed: None,
        extra: None,
    },
    Writer {
        tool: "capture_fixtures",
        style: Style::Record,
        count: 4,
        recipes: &["reuse", "boundExcluded", "overflow", "visited"],
        model: "capture",
        fixtures: "crates/kestrike/src/storage/capture_replay_fixtures",
        directed: (
            "visited",
            concat!(
                "module captureCase {\n  import capture(BOUND = 11).* from \"./capture\"\n",
                "  action recipe = any {\n    all { Set(0).contains(turn), bind(0,0) },\n",
                "    all { Set(1).contains(turn), publish(0) },\n    all { Set(2).contains(turn), start },\n",
                "    all { Set(3, 6, 7).contains(turn), scan },\n    all { Set(4).contains(turn), remove(0) },\n",
                "    all { Set(5).contains(turn), release(0) },\n    all { Set(8).contains(turn), complete },\n",
                "    all { Set(9).contains(turn), crash },\n    all { Set(10).contains(turn), load },\n  }\n}\n",
            ),
        ),
        seeded: None,
        seed: None,
        extra: None,
    },
    Writer {
        tool: "suffix_fixtures",
        style: Style::Record,
        count: 42,
        recipes: &[
            "tombLost",
            "replaceOther",
            "replaceWhole",
            "removeLostInsertRetained",
            "splitCut",
            "midRegion",
            "logFull",
            "chainABC",
            "ringReuse",
            "wrapRefused",
            "sameLevelDamage",
            "frontierBehindHole",
            "crossLevelDamage",
            "exhaustedSuccessor",
            "staleUnit",
            "publishAfterRecordedRemoval",
            "uncertifiedCap",
            "damagedTombReused",
            "splitTombFirstDamaged",
            "splitTombLastDamaged",
            "removedAgain",
            "coldFallback",
            "coldFallbackRemovedKey",
            "coldThenWarm",
            "coldAgain",
            "fallBackUnnames",
            "stopBetweenWrites",
            "splitAtClosedEnd",
            "damageBelowClosedEnd",
            "landBeforeRaise",
            "wholeBehindDamage",
            "damagedTail",
            "appenderWrap",
            "refillTombLanded",
            "refillNeitherLanded",
            "handoffCutExact",
            "handoffCutDamageReported",
            "handoffLostDuringDrain",
            "handoffResumeAdmitsFill",
            "handoffSealed",
            "handoffOnEarlierPublish",
            "handoffPassUnderWay",
        ],
        model: "suffix",
        fixtures: "crates/kestrike/src/storage/suffix_replay_fixtures",
        directed: (
            "uncertifiedCap",
            concat!(
                "module suffixCase {\n  import suffix(BOUND = 9, UNCERTIFIED = 2).* from \"./suffix\"\n",
                "  action recipe = any {\n    all { Set(0).contains(turn), fill(1, 1, false) },\n",
                "    all { Set(1, 4).contains(turn), seal },\n",
                "    all { Set(2, 5).contains(turn), nondet b = pending.oneOf() complete(b) },\n",
                "    all { Set(3).contains(turn), fill(2, 2, false) },\n",
                "    all { Set(6, 8).contains(turn), nondet r = live.filter(x => x.key == 1).oneOf() evict(r) },\n",
                "    all { Set(7).contains(turn), certify },\n  }\n}\n",
            ),
        ),
        seeded: None,
        seed: None,
        extra: None,
    },
    Writer {
        tool: "coverage_fixtures",
        style: Style::Record,
        count: 21,
        recipes: &[
            "successorRefusesAckedFill",
            "successorRefusesAckedFillsOnBothPages",
            "coverLosesToSuccessorFence",
            "confirmAfterFenceTimeout",
            "newerFenceWithdraws",
            "saturationCoveredInFlight",
            "ackBeforeSuccessorFence",
            "successorFenceBeforeCover",
            "rereadAfterCondition",
            "saturateAfterReject",
            "carryAfterConfirm",
            "fenceLosesRace",
            "successorRefusesFillOfAckedResident",
            "successorAdmitsUncoveredKey",
            "fencedBeforeFirstFill",
            "heldEntriesShareOneWrite",
            "heldBesideAWriteLeavesWithTheNext",
            "invalidateOverAConditionReread",
            "invalidateOverARejectionReread",
            "secondEntryBehindAnUnknownWrite",
            "secondEntryAloneBehindAnUnknownWrite",
        ],
        model: "coverage",
        fixtures: "crates/kestrike/src/storage/coverage_replay_fixtures",
        directed: (
            "confirmAfterFenceTimeout",
            concat!(
                "module coverageCase {\n",
                "  import coverage(BOUND = 6, TENURES = 2, FENCED_FIRST = false).* from \"./coverage\"\n",
                "  action recipe = any {\n    all { Set(0, 3).contains(turn), fence(1, 0) },\n",
                "    all { Set(1).contains(turn), applyId(1) },\n    all { Set(2).contains(turn), timeoutId(1) },\n",
                "    all { Set(4).contains(turn), applyId(2) },\n    all { Set(5).contains(turn), replyId(2) },\n",
                "  }\n}\n",
            ),
        ),
        seeded: None,
        seed: None,
        extra: None,
    },
    Writer {
        tool: "preserve_fixtures",
        style: Style::Record,
        count: 9,
        recipes: &[
            "slotsExhausted",
            "warmTakeover",
            "chainABC",
            "fencedCrash",
            "tombCompleted",
            "tombLanded",
            "tombLost",
            "faultLocal",
            "faultRepaired",
        ],
        model: "preserve",
        fixtures: "crates/kestrike/src/net/takeover_history_tests/preserve_replay_fixtures",
        directed: (
            "slotsExhausted",
            concat!(
                "module preserveCase {\n  import preserve(BOUND = 5).* from \"./preserve\"\n",
                "  action recipe = any {\n    all { Set(0).contains(turn), fill(0) },\n",
                "    all { Set(1, 2, 3, 4).contains(turn), capture },\n  }\n}\n",
            ),
        ),
        seeded: None,
        seed: None,
        extra: None,
    },
    Writer {
        tool: "siblings_fixtures",
        style: Style::Record,
        count: 5,
        recipes: &[
            "restart_beside_sibling",
            "undrained_ends_process",
            "kill_then_two_tenures",
            "loss_stops_both",
            "stuck_owner_kept",
        ],
        model: "siblings",
        fixtures: "crates/kestrike/src/storage/device/spdk/drive_tests/siblings_replay_fixtures",
        directed: (
            "loss_stops_both",
            concat!(
                "module siblingsCase {\n  import siblings(BOUND = 6).* from \"./siblings\"\n",
                "  action recipe = any {\n    all { Set(0).contains(turn), start(0) },\n",
                "    all { Set(1).contains(turn), start(1) },\n    all { Set(2).contains(turn), lose },\n",
                "    all { Set(3).contains(turn), hit(1) },\n    all { Set(4).contains(turn), poll(0) },\n",
                "    all { Set(5).contains(turn), poll(1) },\n  }\n}\n",
            ),
        ),
        seeded: None,
        seed: None,
        extra: None,
    },
    Writer {
        tool: "displaced_fixtures",
        style: Style::Record,
        count: 15,
        recipes: &[
            "room-at-the-late-success",
            "resend-beside-its-first-attempt",
            "no-resend-behind-a-made-up-end",
            "slot-behind-a-bad-end",
            "slot-behind-an-unanswered-publication",
            "slot-behind-the-write-that-settles",
            "slot-of-a-publication-that-can-land-no-more",
            "writes-with-no-answer-settle-nothing",
            "granted-room-behind-the-bad-end-of-an-earlier-block",
            "granted-room-behind-the-bad-end-of-a-slot",
            "granted-room-over-an-earlier-tenure-s-place",
            "bound-and-roll",
            "block-again-behind-a-takeover",
            "hole-ahead-of-a-whole-block",
            "hole-at-the-tail",
        ],
        model: "displaced",
        fixtures: "crates/kestrike/src/storage/displaced_replay_fixtures",
        directed: (
            "no-resend-behind-a-made-up-end",
            concat!(
                "module displacedCase {\n  import displaced(END_SELF = false, END_FOREIGN = true, DETACH = true, DISABLE = true, STAYS_LANDED = true, ROADS = Set(\"restart\", \"takeover\", \"attached\"), ",
                "TENURES = 2, BLOCKS = 4, FILLS = 2, STAGES = 3, INVALIDATES = 0, BAD_ENDS = 1, HIDDEN = 0, QUEUE = 2, RETRIES = 1, SPLIT = false, HOLDS_GRANTED = true, EARLY_CUTS = false, COUNTED = true).* from \"./displaced\"\n",
                "  action recipe = any {\n",
                "    all { Set(0).contains(turn), startFill(1, 1, 1) },\n",
                "    all { Set(1, 4).contains(turn), succeeds(\"payload\", 1) },\n",
                "    all { Set(2, 5).contains(turn), insert },\n",
                "    all { Set(3).contains(turn), startFill(2, 2, 1) },\n",
                "    all { Set(6).contains(turn), fails(\"block\", 1, \"made up\", true) },\n",
                "    all { Set(7).contains(turn), lands(\"block\", 0, 1) },\n",
                "    all { Set(8).contains(turn), ends },\n",
                "    all { Set(9).contains(turn), starts(\"restart\") },\n",
                "  }\n}\n",
            ),
        ),
        seeded: None,
        seed: None,
        extra: None,
    },
    Writer {
        tool: "starting_fixtures",
        style: Style::Record,
        count: 14,
        recipes: &[
            "kill_restart",
            "hand_over_then_start",
            "abandoned_hand_over",
            "stop_forwarded",
            "stop_in_hand_over",
            "published_leave",
            "stop_at_once",
            "stop_published_leave",
        ],
        model: "starting",
        fixtures: "crates/kestrike/src/host/starting_replay_fixtures",
        directed: (
            "kill_restart",
            "module startingCase {\n  import starting(BOUND = 9).* from \"./starting\"\n  action \
             recipe = any {\n    all { Set(0, 6).contains(turn), tick(1) },\n    all { Set(1, \
             7).contains(turn), announce },\n    all { Set(2, 8).contains(turn), take },\n    all \
             { Set(3).contains(turn), serve },\n    all { Set(4).contains(turn), kill },\n    all \
             { Set(5).contains(turn), tick(0) },\n  }\n}\n",
        ),
        seeded: Some((
            "step_a",
            "module startingCase {\n  import starting(BOUND = 16).* from \"./starting\"\n}\n",
        )),
        seed: None,
        extra: None,
    },
    Writer {
        tool: "detect_route_fixtures",
        style: KEPT,
        count: 3,
        recipes: &[
            "Reattempted",
            "DeclaredAfterReattempt",
            "NominateAfterReattempt",
        ],
        model: "detect",
        fixtures: "crates/kestrike/src/failover/detect_restart_fixtures",
        directed: (
            "DeclaredAfterReattempt",
            "module coreCase {\n  import detect(BOUND = 10).* from \"./detect\"\n  action recipe = any {\n    all \
             { Set(0).contains(turn), beat(1, 1, false) },\n    all { Set(1, 3, 5, 8).contains(turn), \
             closeWindow(true, false) },\n    all { Set(2).contains(turn), beat(2, 1, false) },\n    all { \
             Set(4).contains(turn), beat(3, 1, false) },\n    all { Set(6).contains(turn), reattempt },\n    all { \
             Set(7).contains(turn), beat(4, 1, false) },\n  }\n}\n",
        ),
        seeded: None,
        seed: Some("0x1169"),
        extra: Some(Extra::Family(&["--family", "restart"])),
    },
];

const KEY: &str = "cores";

const KEPT: Style = Style::Kept {
    key: KEY,
    main: "coreCase",
};

fn record_key(writer: &Writer) -> &'static str {
    match writer.style {
        Style::Kept { key, .. } => key,
        Style::Format
        | Style::Record
        | Style::FormatRecord
        | Style::Recipe
        | Style::RecipeWithTraceCount => writer.model,
    }
}

fn main_module(writer: &Writer) -> String {
    match writer.style {
        Style::Kept { main, .. } => main.to_owned(),
        Style::Format
        | Style::Record
        | Style::FormatRecord
        | Style::Recipe
        | Style::RecipeWithTraceCount => {
            format!("{}Case", writer.model)
        }
    }
}

const SEEDED_BOUNDS: [(&str, &str); 1] = [("put_fixtures", "10")];

pub(super) fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top level resolves")
}

struct Committed {
    name: String,
    bytes: Vec<u8>,
    data: Object,
}

fn committed(writer: &Writer) -> Vec<Committed> {
    let directory = top().join(writer.fixtures);
    let mut traces: Vec<Committed> = fs::read_dir(&directory)
        .expect("the fixture directory reads")
        .map(|entry| entry.expect("the fixture directory lists").path())
        .map(|path| {
            let kind = fs::symlink_metadata(&path).expect("a fixture's type reads");
            assert!(
                kind.is_file() && path.to_string_lossy().ends_with(".itf.json"),
                "{} is a regular .itf.json file",
                path.display()
            );
            let bytes = fs::read(&path).expect("a committed trace reads");
            let text = std::str::from_utf8(&bytes).expect("a committed trace is UTF-8");
            let Value::Object(data) = json::parse(text).expect("a committed trace parses") else {
                panic!("{} holds a JSON value other than an object", path.display());
            };
            let file = path
                .file_name()
                .and_then(OsStr::to_str)
                .expect("a fixture's name is UTF-8");
            let name = file
                .strip_suffix(".itf.json")
                .expect("a fixture ends in .itf.json")
                .to_owned();
            Committed { name, bytes, data }
        })
        .collect();
    traces.sort_by(|left, right| left.name.cmp(&right.name));
    if matches!(writer.extra, Some(Extra::Family(_))) {
        traces.retain(|trace| writer.recipes.contains(&trace.name.as_str()));
    }
    traces
}

fn object<'a>(value: Option<&'a Value>, what: &str) -> &'a Object {
    match value {
        Some(Value::Object(object)) => object,
        _ => panic!("{what} is a JSON object"),
    }
}

fn text<'a>(value: Option<&'a Value>, what: &str) -> &'a str {
    match value {
        Some(Value::String(text)) => text.to_str().expect("a committed trace holds no surrogate"),
        _ => panic!("{what} is a JSON string"),
    }
}

/// `reply` gives every trace a `#meta` of Quint's shape. A committed trace of a record writer holds no
/// `format`, and its reply carries Quint's `ITF`.
fn reply(trace: &Committed) -> String {
    let mut data = trace.data.clone();
    let kept = object(data.get("#meta"), "#meta");
    if kept.get("timestamp").is_some() {
        let mut meta = kept.clone();
        meta.remove(KEY);
        data.insert("#meta", Value::Object(meta));
        return json::text(&Value::Object(data));
    }
    let format = kept
        .get("format")
        .cloned()
        .unwrap_or_else(|| Value::String("ITF".into()));
    let mut meta = Object::new();
    meta.insert("format", format);
    for (key, value) in [
        (
            "format-description",
            "https://apalache-mc.org/docs/adr/015adr-trace.html",
        ),
        ("source", "case.qnt"),
        ("status", "ok"),
        (
            "description",
            "Created by Quint on Fri Nov 27 2026 02:39:48 GMT+0000 (Coordinated Universal Time)",
        ),
    ] {
        meta.insert(key, Value::String(value.into()));
    }
    meta.insert(
        "timestamp",
        json::parse("1795747188123").expect("an integer parses"),
    );
    data.insert("#meta", Value::Object(meta));
    if let Some(Value::Array(states)) = data.get_mut("states") {
        for state in states {
            if let Value::Object(state) = state {
                state.remove("call");
            }
        }
    }
    json::text(&Value::Object(data))
}

/// `expected_call` returns the arguments the writer passes to Quint for `trace`, each ended by a NUL byte.
/// The trace path is relative to the trace directory `<output>/<name>/`, where Quint runs.
fn expected_call(writer: &Writer, trace: &Committed) -> String {
    let record = object(
        object(trace.data.get("#meta"), "#meta").get(record_key(writer)),
        "the writer's record",
    );
    let steps = match (record.get("steps"), record.get("recipe")) {
        (Some(Value::Integer(steps)), _) => steps.to_string(),
        (None, Some(Value::Array(recipe))) if matches!(writer.style, Style::Kept { .. }) => {
            (recipe.len() + 1).to_string()
        }
        (None, Some(Value::Array(recipe))) => recipe.len().to_string(),
        _ => panic!("the record holds an integer steps or a recipe"),
    };
    let mut call = vec!["run", "case.qnt", "--main"]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    call.push(main_module(writer));
    let directed = matches!(record.get("recipe"), Some(Value::Array(recipe)) if !recipe.is_empty());
    let steps = SEEDED_BOUNDS
        .iter()
        .find(|&&(tool, _)| tool == writer.tool && !directed)
        .map_or(steps, |&(_, bound)| bound.to_owned());
    match (directed, writer.style) {
        (true, _) => call.extend(["--step".to_owned(), "recipe".to_owned()]),
        (
            false,
            Style::Record | Style::Recipe | Style::RecipeWithTraceCount | Style::Kept { .. },
        ) => {
            call.extend(["--step".to_owned(), writer.step().to_owned()]);
        }
        (false, Style::Format | Style::FormatRecord) => {}
    }
    for arg in [
        "--backend",
        "typescript",
        "--mbt",
        "--invariant",
        "safety",
        "--seed",
    ] {
        call.push(arg.to_owned());
    }
    let seed = writer
        .seed
        .unwrap_or_else(|| text(record.get("seed"), "seed"));
    call.push(seed.to_owned());
    call.extend(["--max-samples", "1", "--max-steps"].map(str::to_owned));
    call.push(steps);
    if writer.style != Style::Recipe {
        call.extend(["--n-traces", "1"].map(str::to_owned));
    }
    call.push("--out-itf".to_owned());
    call.push(format!("../{}.itf.json", trace.name));
    call.iter().map(|arg| format!("{arg}\0")).collect()
}

fn seed(writer: &Writer, trace: &Committed) -> u64 {
    let record = object(
        object(trace.data.get("#meta"), "#meta").get(record_key(writer)),
        "the writer's record",
    );
    let seed = text(record.get("seed"), "seed");
    u64::from_str_radix(seed.strip_prefix("0x").expect("a seed is 0x-prefixed"), 16)
        .expect("a seed is hexadecimal")
}

const STAND_IN: &str = r#"#!/bin/sh
replies="$(dirname "$0")/replies"
out= prev=
for arg in "$@"; do
  [ "$prev" = --out-itf ] && out=$arg
  prev=$arg
done
name=${out##*/}
name=${name%.itf.json}
[ -f "$replies/$name.call" ] || { echo "stand-in: no trace $name" >&2; exit 3; }
printf '%s\0' "$@" | cmp -s - "$replies/$name.call" || { echo "stand-in: a call of another trace" >&2; exit 3; }
[ "$(pwd -P)" = "$(cat "$replies/$name.dir")" ] || { echo "stand-in: $name runs outside its own directory" >&2; exit 3; }
[ -f case.qnt ] || { echo "stand-in: no case.qnt in the working directory" >&2; exit 3; }
echo "$name" >> "$replies/calls"
echo "stand-in: writing $name"
cat "$replies/$name.reply" > "$out"
"#;

pub(super) use crate::stand_in::executable as write_script;

fn stand_in(
    scratch: &Path,
    writer: &Writer,
    output: &Path,
    reply: impl Fn(&Committed) -> String,
) -> PathBuf {
    let replies = scratch.join("replies");
    fs::create_dir_all(&replies).expect("the replies directory is created");
    for trace in committed(writer) {
        fs::write(
            replies.join(format!("{}.call", trace.name)),
            expected_call(writer, &trace),
        )
        .expect("the expected call is written");
        fs::write(
            replies.join(format!("{}.dir", trace.name)),
            output.join(&trace.name).as_os_str().as_encoded_bytes(),
        )
        .expect("the trace directory is written");
        fs::write(replies.join(format!("{}.reply", trace.name)), reply(&trace))
            .expect("the reply is written");
    }
    let script = scratch.join("quint");
    write_script(&script, STAND_IN);
    script
}

pub(super) fn run(tool: &str, args: &[&OsStr]) -> Output {
    Command::new(BINARY)
        .arg(top())
        .arg(tool)
        .args(args)
        .output()
        .expect("the binary starts")
}

fn write_traces(writer: &Writer, quint: &Path, output: &Path) -> Output {
    let mut args: Vec<&OsStr> = vec![
        "--quint".as_ref(),
        quint.as_os_str(),
        "--output".as_ref(),
        output.as_os_str(),
    ];
    args.extend(writer.args().iter().map(OsStr::new));
    run(writer.tool, &args)
}

fn stderr(output: &Output) -> &str {
    std::str::from_utf8(&output.stderr).expect("standard error is UTF-8")
}

#[test]
fn each_committed_trace_is_written_byte_for_byte() {
    for writer in &WRITERS {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let quint = stand_in(&scratch.0, writer, &output, reply);
        #[cfg(target_os = "linux")]
        let result = {
            let name = "quint-on-path";
            write_script(
                &quint.with_file_name(name),
                r#"#!/bin/sh
[ "$KESTRIKE_WRITER_PROBE" = 'trace replay' ] || exit 4
exec "${0%/*}/quint" "$@"
"#,
            );
            let inherited = std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into());
            let path = std::env::join_paths(
                [scratch.0.join("missing"), scratch.0.clone()]
                    .into_iter()
                    .chain(std::env::split_paths(&inherited)),
            )
            .expect("the search entries join as PATH");
            Command::new(BINARY)
                .arg(top())
                .arg(writer.tool)
                .args(["--quint", name, "--output"])
                .arg(&output)
                .args(writer.args())
                .env("PATH", path)
                .env("KESTRIKE_WRITER_PROBE", "trace replay")
                .output()
                .expect("the writer starts")
        };
        #[cfg(not(target_os = "linux"))]
        let result = write_traces(writer, &quint, &output);
        assert_eq!(
            result.status.code(),
            Some(0),
            "{}: {}",
            writer.tool,
            stderr(&result)
        );
        assert!(
            result.stderr.is_empty(),
            "{} writes nothing to standard error",
            writer.tool
        );
        let traces = committed(writer);
        let mut model = fs::read(top().join("quint").join(format!("{}.qnt", writer.model)))
            .expect("the model reads");
        model.truncate(opening_end(&model));
        for trace in &traces {
            let written = fs::read(output.join(format!("{}.itf.json", trace.name)))
                .expect("the trace is written");
            assert!(
                written == trace.bytes,
                "{}: {} differs from its committed trace",
                writer.tool,
                trace.name
            );
            let copy = fs::read(
                output
                    .join(&trace.name)
                    .join(format!("{}.qnt", writer.model)),
            )
            .expect("copy reads");
            assert!(
                copy == model,
                "{}: the model beside {} differs from the model",
                writer.tool,
                trace.name
            );
        }
        for (name, expected) in [Some(writer.directed), writer.seeded].into_iter().flatten() {
            let case =
                fs::read_to_string(output.join(name).join("case.qnt")).expect("case.qnt reads");
            assert_eq!(case, expected, "{}: case.qnt of {name}", writer.tool);
        }
        let mut entries = 0;
        for entry in fs::read_dir(&output).expect("the output lists") {
            let path = entry.expect("the output lists").path();
            let kind = fs::symlink_metadata(&path).expect("an entry's type reads");
            let name = path
                .file_name()
                .and_then(OsStr::to_str)
                .expect("a UTF-8 name");
            let trace = name.strip_suffix(".itf.json").unwrap_or(name);
            assert!(
                traces.iter().any(|committed| committed.name == trace)
                    && (kind.is_file() == name.ends_with(".itf.json"))
                    && (kind.is_dir() != name.ends_with(".itf.json")),
                "{}: {name} is a trace file or a trace directory",
                writer.tool
            );
            entries += 1;
        }
        assert_eq!(
            entries,
            2 * traces.len(),
            "{}: one trace and one directory for each trace",
            writer.tool
        );
        assert_eq!(
            traces.len(),
            writer.count,
            "{}: the committed traces",
            writer.tool
        );
        let mut order: Vec<String> = writer
            .recipes
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
        let mut seeds: Vec<(u64, String)> = traces
            .iter()
            .filter(|trace| !writer.recipes.contains(&trace.name.as_str()))
            .map(|trace| (seed(writer, trace), trace.name.clone()))
            .collect();
        seeds.sort();
        order.extend(seeds.into_iter().map(|(_, name)| name));
        let calls =
            fs::read_to_string(scratch.0.join("replies/calls")).expect("the calls log reads");
        assert_eq!(
            calls.lines().collect::<Vec<_>>(),
            order,
            "{}: the traces run in order",
            writer.tool
        );
        let printed: String = match writer.style {
            Style::Format | Style::FormatRecord => String::new(),
            Style::Record | Style::Recipe | Style::RecipeWithTraceCount | Style::Kept { .. } => {
                order
                    .iter()
                    .map(|name| format!("stand-in: writing {name}\n"))
                    .collect()
            }
        };
        assert_eq!(
            std::str::from_utf8(&result.stdout).expect("standard output is UTF-8"),
            printed,
            "{}: Quint's standard output",
            writer.tool
        );
    }
}

const CREATION_RECORDING: &str = include_str!("../src/quint_check/creation_fixtures_recorded.json");

fn creation_writer() -> &'static Writer {
    WRITERS
        .iter()
        .find(|writer| writer.tool == "creation_fixtures")
        .unwrap()
}

const CREATION_INPUTS: [&str; 2] = ["creation.qnt", "case.qnt"];

/// On success, `recorded_traces_hold` returns trace names in row order. `model_same` enables the trace
/// and model-copy digest checks.
fn recorded_traces_hold(
    rows: &[Value],
    output: &Path,
    model_same: bool,
) -> Result<Vec<String>, String> {
    let digest = |path: PathBuf| {
        fs::read(&path)
            .map(|bytes| kestrike_tools::python::hexdigest(&bytes))
            .map_err(|error| format!("{}: {error}", path.display()))
    };
    let mut names = Vec::new();
    for value in rows {
        let row = object(Some(value), "trace row");
        let name = text(row.get("name"), "trace name");
        let inputs = object(row.get("inputs"), "trace inputs");
        if inputs.len() != CREATION_INPUTS.len() {
            return Err(format!("{name}: the row names other inputs than the two"));
        }
        for file in CREATION_INPUTS {
            let Some(Value::String(recorded)) = inputs.get(file) else {
                return Err(format!("{name}: the row holds no digest of {file}"));
            };
            let model_bound = file == "creation.qnt";
            if (model_same || !model_bound)
                && digest(output.join(name).join(file))? != recorded.to_str().unwrap()
            {
                return Err(format!("{name}/{file} differs from its recorded digest"));
            }
        }
        if model_same
            && digest(output.join(format!("{name}.itf.json")))?
                != text(row.get("output"), "trace digest")
        {
            return Err(format!(
                "{name}: the trace differs from its recorded digest"
            ));
        }
        names.push(name.to_owned());
    }
    Ok(names)
}

#[test]
fn creation_fixture_writer_matches_the_recorded_files_and_calls() {
    let recorded = parsed(CREATION_RECORDING);
    let Some(Value::Array(rows)) = recorded.get("traces") else {
        panic!("recorded trace rows must be an array");
    };
    let writer = creation_writer();
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let quint = stand_in(&scratch.0, writer, &output, reply);
    let result = write_traces(writer, &quint, &output);
    let success = object(recorded.get("success"), "success");
    let Some(Value::Integer(code)) = success.get("exit") else {
        panic!("the recorded success has an exit code");
    };
    assert_eq!(
        result.status.code().unwrap().to_string(),
        code.to_string(),
        "{}",
        stderr(&result)
    );
    assert_eq!(
        result.stdout,
        text(success.get("stdout"), "stdout").as_bytes()
    );
    assert_eq!(stderr(&result), text(success.get("stderr"), "stderr"));
    assert_eq!(rows.len(), writer.count);
    let blobs = object(
        object(recorded.get("recorded"), "recorded").get("blobs"),
        "blobs",
    );
    let model = fs::read(top().join("quint/creation.qnt")).unwrap();
    let model_same = kestrike_tools::red_green::tree::blob_id::<sha1::Sha1>(&model)
        == text(blobs.get("quint/creation.qnt"), "model blob");
    if !model_same {
        eprintln!(
            "creation: the model's blob differs; passed over the trace and model copy digests"
        );
    }
    let names = recorded_traces_hold(rows, &output, model_same).unwrap();
    let calls = fs::read_to_string(scratch.0.join("replies/calls")).unwrap();
    assert_eq!(calls.lines().collect::<Vec<_>>(), names);

    let altered = |change: &dyn Fn(&mut Object)| {
        let mut rows = rows.clone();
        let Value::Object(row) = &mut rows[25] else {
            panic!("a trace row is an object");
        };
        change(row);
        rows
    };
    let input = |file: &'static str| {
        move |row: &mut Object| {
            let Some(Value::Object(inputs)) = row.get_mut("inputs") else {
                panic!("a trace row holds inputs");
            };
            inputs.insert(file, Value::String("0".repeat(64).into()));
        }
    };
    let refusal = |rows: &[Value], same| recorded_traces_hold(rows, &output, same).unwrap_err();
    let case = altered(&input("case.qnt"));
    for same in [true, false] {
        assert_eq!(
            refusal(&case, same),
            "step_2194/case.qnt differs from its recorded digest"
        );
    }
    let copy = altered(&input("creation.qnt"));
    let trace = altered(&|row| row.insert("output", Value::String("0".repeat(64).into())));
    if model_same {
        assert_eq!(
            refusal(&copy, true),
            "step_2194/creation.qnt differs from its recorded digest"
        );
        assert_eq!(
            refusal(&trace, true),
            "step_2194: the trace differs from its recorded digest"
        );
    }
    assert_eq!(recorded_traces_hold(&copy, &output, false).unwrap(), names);
    assert_eq!(recorded_traces_hold(&trace, &output, false).unwrap(), names);
    let extra = altered(&input("other.qnt"));
    let missing = altered(&|row| {
        let Some(Value::Object(inputs)) = row.get_mut("inputs") else {
            panic!("a trace row holds inputs");
        };
        inputs.remove("case.qnt").unwrap();
        inputs.insert("other.qnt", Value::String("0".repeat(64).into()));
    });
    for same in [true, false] {
        assert_eq!(
            refusal(&extra, same),
            "step_2194: the row names other inputs than the two"
        );
        assert_eq!(
            refusal(&missing, same),
            "step_2194: the row holds no digest of case.qnt"
        );
    }
}

#[test]
fn creation_fixture_writer_matches_the_recorded_refusals() {
    let recorded = parsed(CREATION_RECORDING);
    let rows = object(recorded.get("refusals"), "refusals");
    let writer = creation_writer();
    let names = [
        "missing",
        "short",
        "no_format",
        "bad_json",
        "missing_output",
        "child_failed",
    ];
    assert_eq!(rows.len(), names.len());
    for case in names {
        let row = object(rows.get(case), case);
        let scratch = Scratch::new("test");
        let out = scratch.0.join("out");
        let raw = row
            .get("raw")
            .filter(|value| **value != Value::Null)
            .map(|value| text(Some(value), "raw trace"));
        let actual = match (case, raw) {
            ("missing", _) => run(writer.tool, &[]),
            (_, Some(raw)) => {
                let quint = stand_in(&scratch.0, writer, &out, |_| raw.into());
                write_traces(writer, &quint, &out)
            }
            _ => {
                let quint = scratch.0.join("quint");
                let script = if case == "child_failed" {
                    "#!/bin/sh\necho 'child refused' >&2\nexit 7\n"
                } else {
                    "#!/bin/sh\nexit 0\n"
                };
                write_script(&quint, script);
                write_traces(writer, &quint, &out)
            }
        };
        let Some(Value::Integer(code)) = row.get("exit") else {
            panic!("exit code is an integer");
        };
        assert_eq!(
            actual.status.code().unwrap().to_string(),
            code.to_string(),
            "{case}"
        );
        assert_eq!(
            actual.stdout,
            text(row.get("stdout"), "stdout").as_bytes(),
            "{case}"
        );
        let reason = text(row.get("reason"), "reason");
        let diagnostic = |reason: &str| {
            match case {
            "missing" => format!("usage: creation_fixtures [-h] --quint QUINT --output OUTPUT\ncreation_fixtures: {reason}\n"),
            "short" => format!("creation_fixtures: {reason}\n"),
            "no_format" if reason == "KeyError: 'format'" => "creation_fixtures: <output>/create_then_replay.itf.json: the trace has no '#meta' record with a 'format'\n".into(),
            "bad_json" if reason.starts_with("json.decoder.JSONDecodeError: Expecting value:") => "creation_fixtures: <output>/create_then_replay.itf.json: expected a value at byte 0\n".into(),
            "missing_output" if reason.starts_with("FileNotFoundError: [Errno 2] ") => format!("creation_fixtures: <output>/create_then_replay.itf.json: {}\n", io::Error::from_raw_os_error(libc::ENOENT)),
            "child_failed" if reason.starts_with("subprocess.CalledProcessError: ") => {
                let status = reason.split_once(" returned non-zero exit status ").unwrap().1.trim_end_matches('.');
                format!("creation_fixtures: create_then_replay: Quint ended with exit status: {status}\n")
            }
            _ => panic!("{case}: unrecognized Python refusal {reason}"),
        }
        };
        let expected = |reason| {
            format!(
                "{}{}",
                text(row.get("child_stderr"), "child stderr"),
                diagnostic(reason)
            )
        };
        let observed = stderr(&actual).replace(out.to_str().unwrap(), "<output>");
        assert_eq!(observed, expected(reason), "{case}");
        if case == "short" {
            assert_ne!(observed, expected("altered short-trace refusal"));
        }
        let Some(Value::Array(entries)) = row.get("entries") else {
            panic!("entries must be an array");
        };
        if case == "missing" {
            assert!(!out.exists());
            assert!(entries.is_empty());
            continue;
        }
        let mut actual: Vec<_> = fs::read_dir(&out)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        actual.sort();
        assert_eq!(
            actual,
            entries
                .iter()
                .map(|value| text(Some(value), "entry"))
                .collect::<Vec<_>>(),
            "{case}"
        );
        let file = out.join("create_then_replay.itf.json");
        match raw {
            Some(raw) => assert_eq!(fs::read_to_string(file).unwrap(), raw, "{case}"),
            None => assert!(!file.exists(), "{case}"),
        }
    }
}

#[test]
fn a_trace_generator_writes_its_traces_under_a_relative_output_directory() {
    for writer in &WRITERS {
        let scratch = Scratch::new("test");
        let quint = stand_in(&scratch.0, writer, &scratch.0.join("traces"), reply);
        let result = Command::new(BINARY)
            .arg(top())
            .arg(writer.tool)
            .args([
                "--quint".as_ref(),
                quint.as_os_str(),
                "--output".as_ref(),
                "traces".as_ref(),
            ])
            .args(writer.args())
            .current_dir(&scratch.0)
            .output()
            .expect("the binary starts");
        assert_eq!(
            result.status.code(),
            Some(0),
            "{}: {}",
            writer.tool,
            stderr(&result)
        );
        let mut written: Vec<String> = fs::read_dir(scratch.0.join("traces"))
            .expect("the traces directory lists")
            .map(|entry| {
                let name = entry.expect("an entry lists").file_name();
                name.into_string().expect("a trace's name is UTF-8")
            })
            .filter(|name| name.ends_with(".itf.json"))
            .collect();
        written.sort();
        let expected: Vec<String> = committed(writer)
            .into_iter()
            .map(|trace| format!("{}.itf.json", trace.name))
            .collect();
        assert_eq!(written, expected, "{}", writer.tool);
    }
}

#[test]
fn a_reply_without_meta_is_accepted_by_record_writers_and_refused_by_writers_that_keep_the_format()
{
    for writer in &WRITERS {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let bare = |trace: &Committed| {
            let Ok(Value::Object(mut data)) = json::parse(&reply(trace)) else {
                panic!("a reply is a JSON object");
            };
            data.remove("#meta");
            json::dump(&Value::Object(data))
        };
        let quint = stand_in(&scratch.0, writer, &output, bare);
        let result = write_traces(writer, &quint, &output);
        let first = committed(writer)
            .into_iter()
            .find(|trace| trace.name == writer.recipes[0])
            .expect("the first recipe is committed");
        let file = output.join(format!("{}.itf.json", first.name));
        match writer.style {
            Style::Format | Style::FormatRecord => {
                assert_eq!(result.status.code(), Some(1), "{}", writer.tool);
                assert_eq!(
                    stderr(&result),
                    format!(
                        "{}: {}: the trace has no '#meta' record with a 'format'\n",
                        writer.tool,
                        file.display()
                    )
                );
            }
            Style::Record | Style::Recipe | Style::RecipeWithTraceCount => {
                assert_eq!(
                    result.status.code(),
                    Some(0),
                    "{}: {}",
                    writer.tool,
                    stderr(&result)
                );
                let mut expected = first.data.clone();
                let meta = expected.remove("#meta").expect("the trace holds #meta");
                expected.insert("#meta", meta);
                let written = fs::read_to_string(&file).expect("the trace is written");
                assert_eq!(
                    written,
                    json::dump(&Value::Object(expected)),
                    "{}",
                    writer.tool
                );
            }
            Style::Kept { .. } => {
                assert_eq!(result.status.code(), Some(1), "{}", writer.tool);
                assert_eq!(
                    stderr(&result),
                    format!(
                        "{}: {}: the trace has no '#meta' object\n",
                        writer.tool,
                        file.display()
                    )
                );
                assert!(!output.join(writer.recipes[1]).exists(), "{}", writer.tool);
            }
        }
    }
}

#[test]
fn a_missing_option_exits_2_naming_the_required_options() {
    let result = run("gate_fixtures", &["--quint".as_ref(), "quint".as_ref()]);
    assert_eq!(result.status.code(), Some(2));
    assert!(result.stdout.is_empty());
    assert_eq!(
        stderr(&result),
        "usage: gate_fixtures [-h] --quint QUINT --output OUTPUT\n\
         gate_fixtures: error: the following arguments are required: --output\n"
    );
}

#[test]
fn help_prints_the_usage_on_standard_output_and_exits_0() {
    for flag in ["-h", "--help"] {
        let result = run("marklog_fixtures", &[flag.as_ref()]);
        assert_eq!(result.status.code(), Some(0));
        assert!(result.stderr.is_empty());
        let stdout = std::str::from_utf8(&result.stdout).expect("the help is UTF-8");
        assert!(
            stdout.starts_with("usage: marklog_fixtures [-h] --quint QUINT --output OUTPUT\n"),
            "{stdout}"
        );
    }
}

#[test]
fn an_unknown_tool_exits_2() {
    let result = run("check", &[]);
    assert_eq!(result.status.code(), Some(2));
    let line = stderr(&result);
    let tools = line
        .strip_prefix("kestrike-tools: no tool is named check; the tools are ")
        .and_then(|rest| rest.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("{line}"));
    let tools: Vec<&str> = tools.split(", ").collect();
    assert!(tools.is_sorted(), "{line}");
    for writer in &WRITERS {
        assert!(tools.contains(&writer.tool), "{line}");
    }
}

#[test]
fn an_existing_trace_directory_exits_1_at_that_trace_and_keeps_the_earlier_ones() {
    let writer = &WRITERS[0];
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let quint = stand_in(&scratch.0, writer, &output, reply);
    let second = "a_claim_beside_a_promise_spares_the_promised_units";
    fs::create_dir_all(output.join(second)).expect("the earlier run's directory is made");
    let earlier = output.join(format!("{second}.itf.json"));
    fs::write(&earlier, "earlier").expect("the earlier run's trace is written");
    let result = write_traces(writer, &quint, &output);
    assert_eq!(result.status.code(), Some(1));
    let line = format!(
        "escrow_fixtures: {}: File exists (os error 17)\n",
        output.join(second).display()
    );
    assert_eq!(stderr(&result), line);
    let first = "an_exact_promise_succeeds_and_a_short_one_refuses";
    let kept = fs::read(output.join(format!("{first}.itf.json"))).expect("the first trace stays");
    let expected = committed(writer)
        .into_iter()
        .find(|trace| trace.name == first)
        .expect("the first is committed");
    assert!(kept == expected.bytes, "the first trace is complete");
    assert_eq!(
        fs::read_to_string(&earlier).expect("the earlier run's trace stays"),
        "earlier",
        "the run stops at the second trace before its trace path is cleared"
    );
    assert!(
        !output
            .join("two_builders_interleave_and_each_exit_refunds_once")
            .exists()
    );
}

/// The wrapper around [`stand_in`] exits 1 where the file `fail` stands beside it, before any trace is
/// written; where `fail-after` stands, it first lets the stand-in write a valid trace and then exits 1; with
/// neither it answers as the stand-in does. The control arm without a marker writes the first trace and starts
/// the second, whose call the stand-in refuses.
const FAILING: &str = r#"#!/bin/sh
dir=$(dirname "$0")
[ -e "$dir/fail" ] || [ -e "$dir/fail-after" ] || exec "$dir/quint" "$@"
if [ -e "$dir/fail-after" ]; then "$dir/quint" "$@" || exit 3; fi
echo 'quint: on standard output'
echo 'quint: on standard error' >&2
exit 1
"#;

#[test]
fn a_quint_that_exits_1_ends_the_run_with_exit_1() {
    for writer in &WRITERS {
        let first = writer.recipes[0];
        let second = writer.recipes[1];
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        stand_in(&scratch.0, writer, &output, reply);
        fs::remove_file(scratch.0.join(format!("replies/{second}.call")))
            .expect("the second call is removed");
        let quint = scratch.0.join("failing");
        write_script(&quint, FAILING);
        let control = write_traces(writer, &quint, &output);
        assert_eq!(control.status.code(), Some(1), "{}", writer.tool);
        assert!(
            stderr(&control).ends_with(&format!(
                "stand-in: no trace {second}\n{}: {second}: Quint ended with exit status: 3\n",
                writer.tool
            )),
            "{}: {}",
            writer.tool,
            stderr(&control)
        );
        assert_eq!(
            fs::read(output.join(format!("{first}.itf.json"))).expect("the first trace is written"),
            committed_trace(writer, first).bytes,
            "{}",
            writer.tool
        );
        assert!(output.join(second).exists(), "{}", writer.tool);

        let output = scratch.0.join("failed");
        fs::write(scratch.0.join("fail"), "").expect("the marker is written");
        let result = write_traces(writer, &quint, &output);
        assert_eq!(result.status.code(), Some(1), "{}", writer.tool);
        assert_eq!(
            stderr(&result),
            format!(
                "quint: on standard error\n{}: {first}: Quint ended with exit status: 1\n",
                writer.tool
            )
        );
        let printed = match writer.style {
            Style::Format | Style::FormatRecord => "",
            Style::Record | Style::Recipe | Style::RecipeWithTraceCount | Style::Kept { .. } => {
                "quint: on standard output\n"
            }
        };
        assert_eq!(result.stdout, printed.as_bytes(), "{}", writer.tool);
        assert!(!output.join(format!("{first}.itf.json")).exists());
        assert!(!output.join(second).exists(), "{}", writer.tool);

        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        stand_in(&scratch.0, writer, &output, reply);
        let quint = scratch.0.join("failing");
        write_script(&quint, FAILING);
        fs::write(scratch.0.join("fail-after"), "").expect("the marker is written");
        let result = write_traces(writer, &quint, &output);
        assert_eq!(result.status.code(), Some(1), "{}", writer.tool);
        assert_eq!(
            stderr(&result),
            format!(
                "quint: on standard error\n{}: {first}: Quint ended with exit status: 1\n",
                writer.tool
            )
        );
        let printed = match writer.style {
            Style::Format | Style::FormatRecord => String::new(),
            Style::Record | Style::Recipe | Style::RecipeWithTraceCount | Style::Kept { .. } => {
                format!("stand-in: writing {first}\nquint: on standard output\n")
            }
        };
        assert_eq!(result.stdout, printed.as_bytes(), "{}", writer.tool);
        assert_eq!(
            fs::read(output.join(format!("{first}.itf.json"))).expect("Quint's trace stays"),
            fs::read(scratch.0.join(format!("replies/{first}.reply"))).expect("the reply reads"),
            "{}",
            writer.tool
        );
        assert!(!output.join(second).exists(), "{}", writer.tool);
    }
}

#[test]
fn a_short_trace_exits_1_naming_the_trace_and_keeps_quints_bytes() {
    let short = |trace: &Committed| {
        let Ok(Value::Object(mut data)) = json::parse(&reply(trace)) else {
            panic!("a reply parses as an object");
        };
        if let Some(Value::Array(states)) = data.get_mut("states") {
            states.pop();
        }
        json::text(&Value::Object(data))
    };
    for (tool, stopped) in [
        ("marklog_fixtures", "the trace"),
        ("binder_fixtures", "recipe"),
    ] {
        let writer = WRITERS
            .iter()
            .find(|writer| writer.tool == tool)
            .expect("the writer has a row");
        let [first, second] = [writer.recipes[0], writer.recipes[1]];
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let quint = stand_in(&scratch.0, writer, &output, short);
        let result = write_traces(writer, &quint, &output);
        assert_eq!(result.status.code(), Some(1), "{tool}");
        assert_eq!(
            stderr(&result),
            format!("{tool}: {first}: {stopped} stopped before its final action\n"),
            "{tool}"
        );
        let raw = fs::read(output.join(format!("{first}.itf.json"))).expect("Quint's trace stays");
        assert_eq!(
            raw,
            fs::read(scratch.0.join(format!("replies/{first}.reply"))).expect("the reply reads"),
            "{tool}"
        );
        assert!(!output.join(second).exists(), "{tool}");
    }
}

#[test]
fn a_long_trace_exits_1_naming_the_trace() {
    let writer = &WRITERS[2];
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let long = |trace: &Committed| {
        let mut data = trace.data.clone();
        if let Some(Value::Array(states)) = data.get_mut("states") {
            let last = states.last().cloned().expect("a trace has states");
            states.push(last);
        }
        json::dump(&Value::Object(data))
    };
    let quint = stand_in(&scratch.0, writer, &output, long);
    let result = write_traces(writer, &quint, &output);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        stderr(&result),
        "marklog_fixtures: partly_landed: the trace stopped before its final action\n"
    );
}

fn resized(trace: &Committed, count: usize) -> String {
    let mut data = parsed(&reply(trace));
    let Some(Value::Array(states)) = data.get_mut("states") else {
        panic!("a reply holds states");
    };
    let last = states.last().cloned().expect("a trace has states");
    states.resize(count, last);
    json::text(&Value::Object(data))
}

/// The put writer stops at the first step-count mismatch, reports the actual and declared counts, and
/// preserves Quint's reply bytes. For an eight-state `step_a` reply, the fill writer reports that the
/// trace stopped before its final action.
#[test]
fn a_put_trace_of_another_count_than_its_declared_one_exits_1_with_both_counts() {
    let put = &WRITERS[11];
    for (name, count, held, declared, later) in [
        ("published", 7, "6", 7, "out_of_order"),
        ("step_a", 5, "4", 5, "step_b"),
        ("step_a", 11, "10", 5, "step_b"),
        ("step_a", 0, "-1", 5, "step_b"),
    ] {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let quint = stand_in(&scratch.0, put, &output, |trace| {
            if trace.name == name {
                resized(trace, count)
            } else {
                reply(trace)
            }
        });
        let result = write_traces(put, &quint, &output);
        assert_eq!(result.status.code(), Some(1), "{name} of {count} states");
        assert_eq!(
            stderr(&result),
            format!(
                "put_fixtures: {name}: the trace holds {held} steps, not the {declared} declared\n"
            )
        );
        assert_eq!(
            fs::read(output.join(format!("{name}.itf.json"))).expect("Quint's trace stays"),
            fs::read(scratch.0.join(format!("replies/{name}.reply"))).expect("the reply reads")
        );
        assert!(!output.join(later).exists(), "{name} of {count} states");
        if name == "step_a" {
            assert_eq!(
                fs::read(output.join("published.itf.json")).expect("an earlier trace stays"),
                committed_trace(put, "published").bytes
            );
        }
    }
    let fill = &WRITERS[10];
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let quint = stand_in(&scratch.0, fill, &output, |trace| {
        if trace.name == "step_a" {
            resized(trace, 8)
        } else {
            reply(trace)
        }
    });
    let result = write_traces(fill, &quint, &output);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        stderr(&result),
        "fill_fixtures: step_a: the trace stopped before its final action\n"
    );
    assert_eq!(
        fs::read(output.join("step_a.itf.json")).expect("Quint's trace stays"),
        fs::read(scratch.0.join("replies/step_a.reply")).expect("the reply reads")
    );
    assert!(!output.join("step_b").exists());
}

/// On JSON or UTF-8 decoding failure, the put writer exits with status 1 and reports the trace name and
/// the decoder's error message. The fill writer names the trace's file for the same reply.
#[test]
fn a_put_reply_that_the_reader_refuses_exits_1_naming_the_trace_and_the_readers_words() {
    for (bytes, words) in [
        (b"{".to_vec(), json::parse("{").unwrap_err().to_string()),
        (
            vec![0xff],
            String::from_utf8(vec![0xff]).unwrap_err().to_string(),
        ),
    ] {
        for writer in [&WRITERS[11], &WRITERS[10]] {
            let scratch = Scratch::new("test");
            let output = scratch.0.join("out");
            let quint = stand_in(&scratch.0, writer, &output, reply);
            let first = writer.recipes[0];
            fs::write(scratch.0.join(format!("replies/{first}.reply")), &bytes)
                .expect("the reply is written");
            let result = write_traces(writer, &quint, &output);
            assert_eq!(result.status.code(), Some(1), "{}", writer.tool);
            let expected = if writer.tool == "put_fixtures" {
                format!("put_fixtures: {first}: the trace quint wrote is not JSON: {words}\n")
            } else {
                let file = output.join(format!("{first}.itf.json"));
                format!("{}: {}: {words}\n", writer.tool, file.display())
            };
            assert_eq!(stderr(&result), expected);
            let left = fs::read(output.join(format!("{first}.itf.json"))).expect("the reply stays");
            assert!(left == bytes, "{}: Quint's bytes stand", writer.tool);
            assert!(!output.join(writer.recipes[1]).exists(), "{}", writer.tool);
        }
    }
}

/// When Quint writes `[]`, the put and the fill writer each exit 1 and name the trace's file.
#[test]
fn a_reply_of_an_array_exits_1_naming_the_traces_file() {
    for writer in [&WRITERS[11], &WRITERS[10]] {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let quint = stand_in(&scratch.0, writer, &output, reply);
        let first = writer.recipes[0];
        fs::write(scratch.0.join(format!("replies/{first}.reply")), "[]")
            .expect("the reply is written");
        let result = write_traces(writer, &quint, &output);
        let file = output.join(format!("{first}.itf.json"));
        assert_eq!(result.status.code(), Some(1), "{}", writer.tool);
        assert_eq!(
            stderr(&result),
            format!(
                "{}: {}: the trace is a JSON value other than an object\n",
                writer.tool,
                file.display()
            )
        );
    }
}

/// The writer refuses to launch Quint when `SIGCHLD` is ignored because Linux automatically reaps children on exit.
#[cfg(target_os = "linux")]
#[test]
fn an_ignored_sigchld_ends_the_run_at_the_first_trace() {
    for writer in [&WRITERS[10], &WRITERS[11]] {
        for disposition in [libc::SIG_IGN, libc::SIG_DFL] {
            let scratch = Scratch::new("test");
            let output = scratch.0.join("out");
            let quint = stand_in(&scratch.0, writer, &output, reply);
            let mut command = Command::new(BINARY);
            command.arg(top()).arg(writer.tool).args([
                "--quint".as_ref(),
                quint.as_os_str(),
                "--output".as_ref(),
                output.as_os_str(),
            ]);
            // SAFETY: the `pre_exec` closure calls only the async-signal-safe `libc::signal` and captures
            // `disposition` by value.
            unsafe {
                command.pre_exec(move || {
                    libc::signal(libc::SIGCHLD, disposition);
                    Ok(())
                });
            }
            let result = command.output().expect("the binary starts");
            let first = writer.recipes[0];
            let trace = output.join(format!("{first}.itf.json"));
            let second = output.join(writer.recipes[1]);
            if disposition == libc::SIG_DFL {
                assert_eq!(result.status.code(), Some(0), "{}", stderr(&result));
                assert_eq!(
                    fs::read(&trace).unwrap(),
                    committed_trace(writer, first).bytes
                );
                assert!(second.is_dir(), "{}", writer.tool);
                continue;
            }
            assert_eq!(result.status.code(), Some(1), "{}", writer.tool);
            assert_eq!(
                stderr(&result),
                format!(
                    "{}: {first}: Quint did not start: SIGCHLD is ignored, so the child's exit cannot be read\n",
                    writer.tool
                )
            );
            for path in [trace, second] {
                assert_eq!(
                    fs::symlink_metadata(path).unwrap_err().kind(),
                    io::ErrorKind::NotFound
                );
            }
        }
    }
}

#[test]
fn a_trace_with_null_and_a_float_keeps_both() {
    let writer = &WRITERS[1];
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let quint = stand_in(&scratch.0, writer, &output, |trace| {
        reply(trace).replacen("\"vars\"", "\"x\":null,\"y\":1.5e-7,\"vars\"", 1)
    });
    let result = write_traces(writer, &quint, &output);
    assert_eq!(result.status.code(), Some(0), "{}", stderr(&result));
    let written = fs::read_to_string(output.join("passes.itf.json")).expect("the trace is written");
    let expression = "json.dumps(json.loads('{\"x\":null,\"y\":1.5e-7}'), separators=(',', ':'))";
    let python = "{\"x\":null,\"y\":1.5e-07}";
    let passes = committed_trace(writer, "passes");
    let expected = std::str::from_utf8(&passes.bytes)
        .expect("a committed trace is UTF-8")
        .replacen(
            "\"vars\"",
            &format!("{},\"vars\"", &python[1..python.len() - 1]),
            1,
        );
    assert_eq!(written, expected, "{expression}");
}

#[test]
fn a_relative_output_resolves_against_the_working_directory() {
    let writer = &WRITERS[2];
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let quint = stand_in(&scratch.0, writer, &output, reply);
    let result = Command::new(BINARY)
        .arg(top())
        .arg(writer.tool)
        .args([
            "--quint".as_ref(),
            quint.as_os_str(),
            "--output=out".as_ref(),
        ])
        .current_dir(&scratch.0)
        .output()
        .expect("the binary starts");
    assert_eq!(result.status.code(), Some(0), "{}", stderr(&result));
    assert!(output.join("step_6b0d.itf.json").exists());
}

/// `--quint=--` names the program `--`, which no directory of the test's `PATH` holds: each writer creates
/// the first trace directory, writes the model copy and `case.qnt` there, and exits 1 when the program
/// fails to start.
#[test]
fn a_quint_value_of_two_dashes_names_a_program_that_fails_to_start() {
    for writer in &WRITERS {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let result = Command::new(BINARY)
            .arg(top())
            .arg(writer.tool)
            .args([
                "--quint=--".as_ref(),
                "--output".as_ref(),
                output.as_os_str(),
            ])
            .args(writer.args())
            .env("PATH", &scratch.0)
            .output()
            .expect("the binary starts");
        let first = writer.recipes[0];
        assert_eq!(result.status.code(), Some(1), "{}", writer.tool);
        assert_eq!(
            stderr(&result),
            format!(
                "{}: {first}: Quint did not start: No such file or directory (os error 2)\n",
                writer.tool
            )
        );
        let directory = output.join(first);
        assert!(
            directory.join(format!("{}.qnt", writer.model)).exists()
                && directory.join("case.qnt").exists(),
            "{}",
            writer.tool
        );
        assert!(!output.join(writer.recipes[1]).exists(), "{}", writer.tool);
    }
}

/// `-h=` is refused with exit 2 and the message of `--help=`, on standard error, by every writer, and an
/// absent output directory stays absent while a present one keeps its entries.
#[test]
fn an_empty_value_attached_to_h_exits_2_and_leaves_the_output_as_it_was() {
    for writer in &WRITERS {
        let scratch = Scratch::new("test");
        let absent = scratch.0.join("absent");
        let present = scratch.0.join("present");
        fs::create_dir(&present).expect("the present output is made");
        fs::write(present.join("kept"), "kept").expect("the present output holds a file");
        for output in [&absent, &present] {
            let rest: [&OsStr; 4] = [
                "--quint".as_ref(),
                "quint".as_ref(),
                "--output".as_ref(),
                output.as_os_str(),
            ];
            let first: Vec<&OsStr> = std::iter::once("-h=".as_ref()).chain(rest).collect();
            let last: Vec<&OsStr> = rest.into_iter().chain(["-h=".as_ref()]).collect();
            for args in [first, last] {
                let result = run(writer.tool, &args);
                assert_eq!(result.status.code(), Some(2), "{}", writer.tool);
                assert!(result.stdout.is_empty(), "{}", writer.tool);
                assert_eq!(
                    stderr(&result),
                    format!(
                        "{1}\n{0}: error: argument -h/--help: ignored explicit argument ''\n",
                        writer.tool,
                        writer.usage()
                    )
                );
            }
        }
        assert!(!absent.exists(), "{}", writer.tool);
        let entries: Vec<_> = fs::read_dir(&present)
            .expect("the present output lists")
            .map(|entry| entry.expect("an entry lists").file_name())
            .collect();
        assert_eq!(entries, ["kept"], "{}", writer.tool);
        assert_eq!(
            fs::read_to_string(present.join("kept")).expect("kept reads"),
            "kept"
        );
    }
}

#[test]
fn help_on_a_full_standard_output_exits_120() {
    let full = fs::File::create("/dev/full").expect("/dev/full opens");
    let result = Command::new(BINARY)
        .arg(top())
        .args(["gate_fixtures", "-h"])
        .stdout(full)
        .output()
        .expect("the binary starts");
    assert_eq!(result.status.code(), Some(120));
    assert!(
        stderr(&result).starts_with("gate_fixtures: standard output: "),
        "{}",
        stderr(&result)
    );
}

#[test]
fn a_refusal_on_a_full_standard_error_exits_120() {
    let full = fs::File::create("/dev/full").expect("/dev/full opens");
    let result = Command::new(BINARY)
        .arg(top())
        .args(["gate_fixtures", "--bogus"])
        .stderr(full)
        .output()
        .expect("the binary starts");
    assert_eq!(result.status.code(), Some(120));
}

/// `limited` runs `writer` with the file size limit `limit`, soft and hard, and `SIGXFSZ` at `disposition`.
fn limited(
    writer: &Writer,
    quint: &Path,
    output: &Path,
    limit: usize,
    disposition: libc::sighandler_t,
) -> Output {
    let mut command = Command::new(BINARY);
    command.arg(top()).arg(writer.tool).args([
        "--quint".as_ref(),
        quint.as_os_str(),
        "--output".as_ref(),
        output.as_os_str(),
    ]);
    bounded(command, limit, disposition)
}

/// The executed binary inherits `limit` bytes as its soft and hard ceiling on file growth.
fn bounded(mut command: Command, limit: usize, disposition: libc::sighandler_t) -> Output {
    let limit = libc::rlim_t::try_from(limit).expect("the limit fits rlim_t");
    started(&mut command, disposition, None);
    // SAFETY: the closure calls `setrlimit`, one system call that allocates nothing and takes no lock on
    // glibc, and reads the copied `limit`.
    unsafe {
        command.pre_exec(move || {
            let bound = libc::rlimit {
                rlim_cur: limit,
                rlim_max: limit,
            };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &bound) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.output().expect("the binary starts")
}

/// A hard `RLIMIT_CORE` of 0 suppresses file-based core dumps when the default `SIGXFSZ` action terminates
/// a writer. Linux still sends the dump to a configured pipe handler.
#[test]
fn a_bounded_child_starts_with_a_core_limit_of_0() {
    for disposition in [libc::SIG_DFL, libc::SIG_IGN] {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "ulimit -H -c"]);
        let result = bounded(command, 1 << 20, disposition);
        assert_eq!(
            (
                result.status.code(),
                String::from_utf8_lossy(&result.stdout)
            ),
            (Some(0), "0\n".into()),
            "{disposition}: {}",
            stderr(&result)
        );
    }
}

/// With `SIGXFSZ` set to `SIG_DFL` and unblocked, a writer exits 120 when `RLIMIT_FSIZE` cuts off its output
/// to a regular file: the help on standard output, a parser refusal and a failed run's diagnostic on
/// standard error, each into an empty file and into a file already at the limit. Under a limit of 1 MiB the
/// writer preserves the exit status for each invocation when its output fits.
#[test]
fn a_stream_that_the_file_size_limit_stops_exits_120() {
    for writer in [&WRITERS[10], &WRITERS[11]] {
        for (arg, stream, code) in [
            ("-h", "stdout", 0),
            ("--bogus", "stderr", 2),
            ("--quint", "stderr", 1),
        ] {
            for (limit, filled, expected) in [(16, 0, 120), (16, 16, 120), (1 << 20, 0, code)] {
                let scratch = Scratch::new("test");
                let path = scratch.0.join(stream);
                fs::write(&path, vec![b'.'; filled]).expect("the stream's file is made");
                let file = fs::OpenOptions::new()
                    .append(true)
                    .open(&path)
                    .expect("the stream's file opens");
                let mut command = Command::new(BINARY);
                command.arg(top()).arg(writer.tool).arg(arg);
                if arg == "--quint" {
                    command
                        .arg("/nonexistent/quint")
                        .arg("--output")
                        .arg(scratch.0.join("out"));
                }
                if stream == "stdout" {
                    command.stdout(file);
                } else {
                    command.stderr(file);
                }
                let result = bounded(command, limit, libc::SIG_DFL);
                let what = format!(
                    "{} {arg} at a limit of {limit} behind {filled} bytes",
                    writer.tool
                );
                assert_eq!(
                    result.status.code(),
                    Some(expected),
                    "{what}: {:?}",
                    result.status
                );
                if stream == "stdout" && expected == 120 {
                    assert!(
                        stderr(&result).starts_with(&format!("{}: standard output: ", writer.tool)),
                        "{what}: {}",
                        stderr(&result)
                    );
                }
            }
        }
    }
}

/// A model copy one byte over the file size limit is refused before its write: the writer exits 1 with one
/// line naming the copy, with `SIGXFSZ` at its default action and ignored, and the trace's directory stays
/// empty. At a limit equal to the model's size the copy is written whole.
#[test]
fn a_model_copy_over_the_file_size_limit_exits_1_and_writes_no_byte_of_it() {
    let writer = &WRITERS[1];
    let model =
        fs::read(top().join(format!("quint/{}.qnt", writer.model))).expect("the model reads");
    let first = writer.recipes[0];
    for disposition in [libc::SIG_DFL, libc::SIG_IGN] {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let quint = stand_in(&scratch.0, writer, &output, reply);
        let result = limited(writer, &quint, &output, model.len() - 1, disposition);
        let copy = output.join(format!("{first}/{}.qnt", writer.model));
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        assert_eq!(
            stderr(&result),
            format!(
                "{}: {}: File too large (os error 27)\n",
                writer.tool,
                copy.display()
            )
        );
        let left: Vec<_> = fs::read_dir(output.join(first))
            .expect("the trace's directory stays")
            .collect();
        assert!(left.is_empty(), "{left:?}");
        let listed: Vec<_> = fs::read_dir(&output).expect("the output lists").collect();
        assert_eq!(listed.len(), 1, "{listed:?}");
    }
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let quint = stand_in(&scratch.0, writer, &output, reply);
    let result = limited(writer, &quint, &output, model.len(), libc::SIG_DFL);
    let copy =
        fs::read(output.join(format!("{first}/{}.qnt", writer.model))).expect("the copy reads");
    assert!(copy == model, "the copy is whole");
    assert_eq!(result.status.code(), Some(0), "{}", stderr(&result));
}

/// When the rewritten trace exceeds the file size limit, the writer exits 1 with one line naming the rewrite's
/// new file, removes that file, and leaves Quint's trace at the trace path, with `SIGXFSZ` ignored and with
/// its default action.
#[test]
fn a_rewrite_that_passes_the_file_size_limit_exits_1_and_leaves_quints_trace() {
    for (writer, disposition) in [
        (&WRITERS[1], libc::SIG_IGN),
        (&WRITERS[3], libc::SIG_IGN),
        (&WRITERS[8], libc::SIG_IGN),
        (&WRITERS[1], libc::SIG_DFL),
        (&WRITERS[3], libc::SIG_DFL),
        (&WRITERS[8], libc::SIG_DFL),
    ] {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let pad = fs::metadata(top().join(format!("quint/{}.qnt", writer.model)))
            .expect("the model reads")
            .len();
        let padded = |trace: &Committed| {
            let Ok(Value::Object(mut data)) = json::parse(&reply(trace)) else {
                panic!("a reply is a JSON object");
            };
            let mut meta = Object::new();
            meta.insert("format", Value::String("ITF".into()));
            data.insert("#meta", Value::Object(meta));
            let pad = "x".repeat(usize::try_from(pad).expect("the model's size fits usize"));
            data.insert("pad", Value::String(pad.as_str().into()));
            json::dump(&Value::Object(data))
        };
        let quint = stand_in(&scratch.0, writer, &output, padded);
        let first = writer.recipes[0];
        let raw =
            fs::read(scratch.0.join(format!("replies/{first}.reply"))).expect("the reply reads");
        let result = limited(writer, &quint, &output, raw.len() + 8, disposition);
        let staged = output.join(format!("{first}/{first}.itf.json.new"));
        assert_eq!(result.status.code(), Some(1), "{}", stderr(&result));
        assert_eq!(
            stderr(&result),
            format!(
                "{}: {}: File too large (os error 27)\n",
                writer.tool,
                staged.display()
            )
        );
        let left = fs::read(output.join(format!("{first}.itf.json"))).expect("the trace stays");
        assert!(left == raw, "{}: Quint's trace stands", writer.tool);
        assert!(!staged.exists(), "{}: the new file is removed", writer.tool);
        assert!(!output.join(writer.recipes[1]).exists());
    }
}

fn committed_trace(writer: &Writer, name: &str) -> Committed {
    committed(writer)
        .into_iter()
        .find(|trace| trace.name == name)
        .unwrap_or_else(|| panic!("{name} is committed"))
}

pub(super) fn parsed(text: &str) -> Object {
    match json::parse(text) {
        Ok(Value::Object(data)) => data,
        other => panic!("a reply parses as an object: {other:?}"),
    }
}

/// `--output=--` names the directory `--` of the working directory, and every writer writes each of its
/// traces there.
#[test]
fn an_output_value_of_two_dashes_names_a_directory_of_the_working_directory() {
    for writer in &WRITERS {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("--");
        let quint = stand_in(&scratch.0, writer, &output, reply);
        let result = Command::new(BINARY)
            .arg(top())
            .arg(writer.tool)
            .args([
                "--quint".as_ref(),
                quint.as_os_str(),
                "--output=--".as_ref(),
            ])
            .args(writer.args())
            .current_dir(&scratch.0)
            .output()
            .expect("the binary starts");
        assert_eq!(
            result.status.code(),
            Some(0),
            "{}: {}",
            writer.tool,
            stderr(&result)
        );
        assert_written(writer, &output);
    }
}

/// An output path holding Quint's sequence template `{seq}` holds each trace byte for byte, since the
/// stand-in accepts only the call with `--out-itf ../<name>.itf.json` run in `<output>/<name>/`.
#[test]
fn an_output_path_with_a_sequence_template_holds_each_trace_byte_for_byte() {
    for writer in [&WRITERS[1], &WRITERS[3], &WRITERS[8]] {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out{seq}");
        let quint = stand_in(&scratch.0, writer, &output, reply);
        let result = write_traces(writer, &quint, &output);
        assert_eq!(
            result.status.code(),
            Some(0),
            "{}: {}",
            writer.tool,
            stderr(&result)
        );
        assert_written(writer, &output);
    }
}

/// Each writer that keeps Quint's `format` copies the value of the first trace's `#meta`, and refuses the
/// second trace, whose `#meta` stands without `format`, before the third starts.
#[test]
fn the_format_is_copied_from_quints_meta_and_a_missing_one_exits_1() {
    for writer in [&WRITERS[1], &WRITERS[8]] {
        let [first, second, third] = [writer.recipes[0], writer.recipes[1], writer.recipes[2]];
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let quint = stand_in(&scratch.0, writer, &output, |trace| {
            let mut data = parsed(&reply(trace));
            let Some(Value::Object(meta)) = data.get_mut("#meta") else {
                panic!("a reply has #meta");
            };
            if trace.name == first {
                meta.insert("format", Value::String("ITF-x".into()));
            } else {
                meta.remove("format");
            }
            json::text(&Value::Object(data))
        });
        let result = write_traces(writer, &quint, &output);
        assert_eq!(result.status.code(), Some(1), "{}", writer.tool);
        let written = fs::read_to_string(output.join(format!("{first}.itf.json")))
            .expect("the first trace reads");
        let expected = String::from_utf8(committed_trace(writer, first).bytes)
            .expect("a committed trace is UTF-8")
            .replacen(r#""format":"ITF""#, r#""format":"ITF-x""#, 1);
        assert_eq!(written, expected, "{}", writer.tool);
        let file = output.join(format!("{second}.itf.json"));
        assert_eq!(
            stderr(&result),
            format!(
                "{}: {}: the trace has no '#meta' record with a 'format'\n",
                writer.tool,
                file.display()
            )
        );
        assert_eq!(
            fs::read(&file).expect("Quint's trace stays"),
            fs::read(scratch.0.join(format!("replies/{second}.reply"))).expect("the reply reads"),
            "{}",
            writer.tool
        );
        assert!(!output.join(third).exists(), "{}", writer.tool);
    }
}

#[test]
fn a_trace_the_reader_refuses_exits_1_naming_its_file_and_the_byte() {
    let writer = &WRITERS[1];
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let quint = stand_in(&scratch.0, writer, &output, |trace| {
        let mut text = reply(trace);
        text.insert(text.len() - 1, ',');
        text
    });
    let result = write_traces(writer, &quint, &output);
    assert_eq!(result.status.code(), Some(1));
    let shown = stderr(&result);
    let prefix = format!(
        "gate_fixtures: {}: ",
        output.join("passes.itf.json").display()
    );
    assert!(
        shown.starts_with(&prefix) && shown.contains(" at byte ") && shown.ends_with('\n'),
        "json.loads of a trace ending in ',}}' raises JSONDecodeError: {shown}"
    );
    assert_eq!(shown.lines().count(), 1, "{shown}");
}

/// A relative `--output` resolves against the working directory, and the line names the trace by its
/// absolute path.
#[test]
fn a_trace_without_states_exits_1_naming_its_file() {
    let writer = &WRITERS[1];
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let quint = stand_in(&scratch.0, writer, &output, |trace| {
        let mut data = parsed(&reply(trace));
        data.remove("states");
        json::text(&Value::Object(data))
    });
    let result = Command::new(BINARY)
        .arg(top())
        .arg(writer.tool)
        .args([
            "--quint".as_ref(),
            quint.as_os_str(),
            "--output=out".as_ref(),
        ])
        .current_dir(&scratch.0)
        .output()
        .expect("the binary starts");
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        stderr(&result),
        format!(
            "gate_fixtures: {}: the trace has no key 'states'\n",
            output.join("passes.itf.json").display()
        )
    );
}

#[test]
fn a_seeded_marklog_step_without_picks_exits_1_naming_its_file() {
    let writer = &WRITERS[2];
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let quint = stand_in(&scratch.0, writer, &output, |trace| {
        let mut data = parsed(&reply(trace));
        if trace.name == "step_6b01"
            && let Some(Value::Array(states)) = data.get_mut("states")
            && let Some(Value::Object(state)) = states.get_mut(1)
        {
            state.remove("mbt::nondetPicks");
        }
        json::text(&Value::Object(data))
    });
    let result = write_traces(writer, &quint, &output);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        stderr(&result),
        format!(
            "marklog_fixtures: {}: no key 'mbt::nondetPicks'\n",
            output.join("step_6b01.itf.json").display()
        )
    );
    assert!(!output.join("step_6b02").exists());
}

#[test]
fn a_quint_that_cannot_start_exits_1_naming_the_trace() {
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let result = write_traces(&WRITERS[1], Path::new("/nonexistent/quint"), &output);
    assert_eq!(result.status.code(), Some(1));
    assert!(
        stderr(&result).starts_with("gate_fixtures: passes: Quint did not start: "),
        "{}",
        stderr(&result)
    );
    assert!(!output.join("busy_then_foreign_registrant").exists());
}

/// Quint runs in the trace's directory, so a relative `--quint` with a `/` names a file there: from
/// `<scratch>/out/<name>/`, `../../quint` is the stand-in, while from the test's working directory, the
/// crate's directory, it names the checkout's `quint/` directory.
#[test]
fn a_relative_quint_with_a_slash_names_a_file_in_the_trace_directory() {
    let writer = &WRITERS[1];
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    stand_in(&scratch.0, writer, &output, reply);
    let result = write_traces(writer, Path::new("../../quint"), &output);
    assert_eq!(result.status.code(), Some(0), "{}", stderr(&result));
    assert!(output.join("step_1228.itf.json").exists());
}

/// The stand-in compares the whole argument vector, argument boundaries included, so a recorded call that
/// joins two arguments into one is refused and the writer exits 1 after the stand-in's own line.
#[test]
fn the_stand_in_refuses_a_call_that_differs_from_the_recorded_one() {
    let writer = &WRITERS[1];
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let quint = stand_in(&scratch.0, writer, &output, reply);
    let call = scratch.0.join("replies/passes.call");
    let recorded = fs::read_to_string(&call).expect("the call reads");
    let joined = recorded.replacen("--invariant\0safety\0", "--invariant safety\0", 1);
    assert_ne!(joined, recorded);
    fs::write(&call, joined).expect("the call is rewritten");
    let result = write_traces(writer, &quint, &output);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        stderr(&result),
        "stand-in: a call of another trace\ngate_fixtures: passes: Quint ended with exit status: 3\n"
    );
}

/// The state count compares the length of the `states` value, so a string or an object of `steps + 1`
/// characters or members passes the check and is written under the writer's record.
#[test]
fn a_states_value_of_the_right_length_passes_the_count_whatever_its_type() {
    for (writer, name) in [
        (
            &WRITERS[0],
            "an_exact_promise_succeeds_and_a_short_one_refuses",
        ),
        (&WRITERS[1], "passes"),
        (kept_writer("detect_route_fixtures", "detect"), "incident"),
        (kept_writer("detect_route_fixtures", "route"), "conflict_ab"),
        (
            kept_writer("detect_witness_fixtures", "detect"),
            "Heartbeat",
        ),
    ] {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let replace = |data: &mut Object| {
            let Some(Value::Array(states)) = data.get("states") else {
                panic!("a committed trace holds states");
            };
            let count = states.len();
            let value = if writer.model == "escrow" {
                Value::String("s".repeat(count).as_str().into())
            } else {
                let mut members = Object::new();
                for at in 0..count {
                    members.insert(format!("m{at}"), Value::Bool(true));
                }
                Value::Object(members)
            };
            data.insert("states", value);
        };
        let quint = stand_in(&scratch.0, writer, &output, |trace| {
            let mut data = parsed(&reply(trace));
            if trace.name == name {
                replace(&mut data);
            }
            json::text(&Value::Object(data))
        });
        let result = write_traces(writer, &quint, &output);
        assert_eq!(result.status.code(), Some(0), "{}", stderr(&result));
        let mut expected = committed_trace(writer, name).data;
        replace(&mut expected);
        assert_eq!(
            fs::read_to_string(output.join(format!("{name}.itf.json"))).expect("the trace reads"),
            json::dump(&Value::Object(expected)),
            "{}",
            writer.tool
        );
    }
}

/// The prefix writer's hook holds `states` to an array of state objects. A string, an object and an array with
/// a member that is no object, each of the trace's length, exit 1 at that trace, whose file gets no record
/// under `#meta.prefix`.
#[test]
fn a_prefix_states_value_that_is_no_array_of_objects_exits_1_with_no_record() {
    let writer = WRITERS
        .iter()
        .find(|writer| writer.tool == "prefix_fixtures")
        .expect("the prefix writer is listed");
    let name = "ceWarm";
    let no_array = "'states' is a JSON value other than an array";
    for (shape, refusal) in [
        ("string", no_array),
        ("object", no_array),
        ("member", "state 1: a JSON value other than an object"),
    ] {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let quint = stand_in(&scratch.0, writer, &output, |trace| {
            let mut data = parsed(&reply(trace));
            if trace.name == name {
                let Some(Value::Array(mut states)) = data.get("states").cloned() else {
                    panic!("a committed trace holds states");
                };
                let value = match shape {
                    "string" => Value::String("s".repeat(states.len()).as_str().into()),
                    "object" => {
                        let mut members = Object::new();
                        for at in 0..states.len() {
                            members.insert(format!("m{at}"), Value::Bool(true));
                        }
                        Value::Object(members)
                    }
                    _ => {
                        states[1] = Value::Bool(true);
                        Value::Array(states)
                    }
                };
                data.insert("states", value);
            }
            json::text(&Value::Object(data))
        });
        let result = write_traces(writer, &quint, &output);
        let file = output.join(format!("{name}.itf.json"));
        assert_eq!(
            stderr(&result),
            format!("prefix_fixtures: {}: {refusal}\n", file.display()),
            "{shape}"
        );
        assert_eq!(result.status.code(), Some(1), "{shape}");
        let left = parsed(&fs::read_to_string(&file).expect("the child's output stays"));
        let meta = object(left.get("#meta"), "#meta");
        assert!(meta.get("prefix").is_none(), "{shape}: {meta:?}");
    }
}

#[test]
fn a_read_only_standard_stream_exits_120() {
    let read_only = || fs::File::open("/dev/null").expect("/dev/null opens");
    let help = Command::new(BINARY)
        .arg(top())
        .args(["gate_fixtures", "-h"])
        .stdout(read_only())
        .stderr(Stdio::null())
        .status()
        .expect("the binary starts");
    assert_eq!(help.code(), Some(120));
    let refusal = Command::new(BINARY)
        .arg(top())
        .args(["gate_fixtures", "--bogus"])
        .stderr(read_only())
        .status()
        .expect("the binary starts");
    assert_eq!(refusal.code(), Some(120));
}

/// `reverse_sets` reverses every `#set` array inside `value`.
fn reverse_sets(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(reverse_sets),
        Value::Object(object) => {
            if let Some(Value::Array(items)) = object.get_mut("#set") {
                items.reverse();
            }
            let keys: Vec<String> = object
                .iter()
                .map(|(key, _)| {
                    key.to_str()
                        .expect("a trace key holds no surrogate")
                        .to_owned()
                })
                .collect();
            for key in keys {
                if let Some(member) = object.get_mut(&key) {
                    reverse_sets(member);
                }
            }
        }
        Value::String(_) | Value::Integer(_) | Value::Float(_) | Value::Bool(_) | Value::Null => {}
    }
}

/// A seeded marklog `call` lists a set's pages in ascending order whatever order Quint's `#set` holds.
#[test]
fn a_seeded_marklog_call_sorts_the_pages_of_each_set() {
    let writer = &WRITERS[2];
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let mut reversed = 0;
    for trace in committed(writer) {
        let mut data = parsed(&reply(&trace));
        let before = json::text(&Value::Object(data.clone()));
        if let Some(states) = data.get_mut("states") {
            reverse_sets(states);
        }
        if json::text(&Value::Object(data)) != before && trace.name.starts_with("step_") {
            reversed += 1;
        }
    }
    assert!(
        reversed > 0,
        "some seeded trace holds a set of two or more pages"
    );
    let quint = stand_in(&scratch.0, writer, &output, |trace| {
        let mut data = parsed(&reply(trace));
        if let Some(states) = data.get_mut("states") {
            reverse_sets(states);
        }
        json::text(&Value::Object(data))
    });
    let result = write_traces(writer, &quint, &output);
    assert_eq!(result.status.code(), Some(0), "{}", stderr(&result));
    for trace in committed(writer)
        .iter()
        .filter(|trace| trace.name.starts_with("step_"))
    {
        let Value::Object(written) = json::parse(
            &fs::read_to_string(output.join(format!("{}.itf.json", trace.name)))
                .expect("the trace reads"),
        )
        .expect("the trace parses") else {
            panic!("the trace is an object");
        };
        let calls = |data: &Object| match data.get("states") {
            Some(Value::Array(states)) => states
                .iter()
                .map(|state| match state {
                    Value::Object(state) => state.get("call").map(json::text),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            _ => panic!("a trace holds states"),
        };
        assert_eq!(calls(&written), calls(&trace.data), "{}", trace.name);
    }
}

fn kept() -> impl Iterator<Item = &'static Writer> {
    WRITERS
        .iter()
        .filter(|writer| matches!(writer.style, Style::Kept { .. }))
}

fn kept_writer(tool: &str, set: &str) -> &'static Writer {
    let named = |writer: &&Writer| match writer.args().last() {
        Some(family) => *family == set,
        None => writer.model == set,
    };
    kept()
        .filter(|writer| writer.tool == tool)
        .find(named)
        .unwrap_or_else(|| panic!("{tool} has a Kept writer for {set}"))
}

#[test]
fn the_family_is_required_one_of_its_choices_and_the_last_given_stands() {
    let usage = "usage: detect_route_fixtures [-h] --quint QUINT --family {detect,route,restart} --output OUTPUT";
    for (args, message) in [
        (
            &["--quint", "q", "--output", "o"][..],
            "the following arguments are required: --family",
        ),
        (
            &["--family", "x", "--quint", "q"],
            "argument --family: invalid choice: 'x' (choose from 'detect', 'route', 'restart')",
        ),
        (
            &[
                "--family=Detect",
                "--family",
                "route",
                "--quint",
                "q",
                "--output",
                "o",
            ],
            "argument --family: invalid choice: 'Detect' (choose from 'detect', 'route', 'restart')",
        ),
        (
            &["--family", "--quint", "q", "--output", "o"],
            "argument --family: expected one argument",
        ),
        (
            &[],
            "the following arguments are required: --quint, --family, --output",
        ),
    ] {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let result = run("detect_route_fixtures", &args);
        assert_eq!(result.status.code(), Some(2), "{args:?}");
        assert!(result.stdout.is_empty(), "{args:?}");
        assert_eq!(
            stderr(&result),
            format!("{usage}\ndetect_route_fixtures: error: {message}\n"),
            "{args:?}"
        );
    }
    let help = run("detect_route_fixtures", &["--help".as_ref()]);
    assert_eq!(help.status.code(), Some(0));
    let text = std::str::from_utf8(&help.stdout).expect("the help is UTF-8");
    assert!(text.starts_with(&format!("{usage}\n\n")), "{text}");
    assert!(
        text.ends_with(
            "\n  -h, --help            show this help message and exit\n  --quint QUINT\n  --family \
             {detect,route,restart}\n  --output OUTPUT\n"
        ),
        "{text}"
    );
    let route = kept_writer("detect_route_fixtures", "route");
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let quint = stand_in(&scratch.0, route, &output, reply);
    let result = run(
        route.tool,
        &[
            "--fam=detect".as_ref(),
            "--family".as_ref(),
            "route".as_ref(),
            "--quint".as_ref(),
            quint.as_os_str(),
            "--output".as_ref(),
            output.as_os_str(),
        ],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr(&result));
    for trace in committed(route) {
        let written = fs::read(output.join(format!("{}.itf.json", trace.name)))
            .expect("the route trace is written");
        assert!(written == trace.bytes, "{}", trace.name);
    }
    assert!(!output.join("incident").exists());
    let witness = run(
        "detect_witness_fixtures",
        &[
            "--family".as_ref(),
            "detect".as_ref(),
            "--quint".as_ref(),
            "q".as_ref(),
            "--output".as_ref(),
            "o".as_ref(),
        ],
    );
    assert_eq!(witness.status.code(), Some(2));
    assert_eq!(
        stderr(&witness),
        "usage: detect_witness_fixtures [-h] --quint QUINT --output OUTPUT\ndetect_witness_fixtures: error: \
         unrecognized arguments: --family detect\n"
    );
}

#[test]
fn a_kept_trace_short_of_its_recipe_or_one_state_long_exits_1_and_keeps_quints_bytes() {
    for (writer, long) in kept().flat_map(|writer| [(writer, false), (writer, true)]) {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let short = |trace: &Committed| {
            let Ok(Value::Object(mut data)) = json::parse(&reply(trace)) else {
                panic!("a reply parses as an object");
            };
            if let Some(Value::Array(states)) = data.get_mut("states") {
                if long {
                    let last = states.last().cloned().expect("a trace has states");
                    states.push(last);
                } else {
                    states.pop();
                }
            }
            json::text(&Value::Object(data))
        };
        let quint = stand_in(&scratch.0, writer, &output, short);
        let result = write_traces(writer, &quint, &output);
        let first = writer.recipes[0];
        assert_eq!(result.status.code(), Some(1), "{}", writer.tool);
        assert_eq!(
            stderr(&result),
            format!(
                "{}: {first}: recipe stopped before its final action\n",
                writer.tool
            )
        );
        assert_eq!(
            fs::read(output.join(format!("{first}.itf.json"))).expect("Quint's trace stays"),
            fs::read(scratch.0.join(format!("replies/{first}.reply"))).expect("the reply reads"),
            "{}",
            writer.tool
        );
        assert!(!output.join(writer.recipes[1]).exists(), "{}", writer.tool);
    }
}

#[test]
fn a_kept_trace_that_is_no_json_exits_1_with_the_readers_words() {
    for writer in kept() {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let quint = stand_in(&scratch.0, writer, &output, |_| "not json".to_owned());
        let result = write_traces(writer, &quint, &output);
        let first = writer.recipes[0];
        assert_eq!(result.status.code(), Some(1), "{}", writer.tool);
        let shown = stderr(&result);
        let prefix = format!("{}: {first}: Quint wrote no readable trace: ", writer.tool);
        assert!(
            shown.starts_with(&prefix) && shown.len() > prefix.len() + 1 && shown.ends_with('\n'),
            "{shown}"
        );
        assert_eq!(shown.lines().count(), 1, "{shown}");
        assert!(!output.join(writer.recipes[1]).exists(), "{}", writer.tool);
    }
}

#[test]
fn a_kept_meta_that_is_no_object_exits_1_and_one_quint_wrote_keeps_its_place() {
    let writer = kept_writer("detect_route_fixtures", "detect");
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let listed = |trace: &Committed| {
        let Ok(Value::Object(mut data)) = json::parse(&reply(trace)) else {
            panic!("a reply parses as an object");
        };
        data.insert("#meta", Value::Array(Vec::new()));
        json::text(&Value::Object(data))
    };
    let quint = stand_in(&scratch.0, writer, &output, listed);
    let result = write_traces(writer, &quint, &output);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        stderr(&result),
        format!(
            "detect_route_fixtures: {}: the trace has no '#meta' object\n",
            output.join("incident.itf.json").display()
        )
    );

    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let early = |trace: &Committed| {
        let Ok(Value::Object(mut data)) = json::parse(&reply(trace)) else {
            panic!("a reply parses as an object");
        };
        let Some(Value::Object(quint)) = data.remove("#meta") else {
            panic!("a reply holds #meta");
        };
        let mut meta = Object::new();
        meta.insert(KEY, Value::Null);
        for (key, value) in quint.iter() {
            meta.insert(key.clone(), value.clone());
        }
        data.insert("#meta", Value::Object(meta));
        json::text(&Value::Object(data))
    };
    let quint = stand_in(&scratch.0, writer, &output, early);
    let result = write_traces(writer, &quint, &output);
    assert_eq!(result.status.code(), Some(0), "{}", stderr(&result));
    for trace in committed(writer) {
        let written = parsed(
            &fs::read_to_string(output.join(format!("{}.itf.json", trace.name)))
                .expect("the trace reads"),
        );
        let meta = object(written.get("#meta"), "#meta");
        let keys: Vec<&str> = meta
            .iter()
            .map(|(key, _)| key.to_str().expect("a key holds no surrogate"))
            .collect();
        assert_eq!(keys.first(), Some(&KEY), "{}", trace.name);
        assert_eq!(
            meta.get(KEY),
            object(trace.data.get("#meta"), "#meta").get(KEY),
            "{}",
            trace.name
        );
    }
}

const BASE: &Writer = &WRITERS[12];
const DEEP: &Writer = &WRITERS[13];

fn assert_written(writer: &Writer, output: &Path) {
    for trace in committed(writer) {
        let written = fs::read(output.join(format!("{}.itf.json", trace.name)))
            .unwrap_or_else(|error| panic!("{}: {}: {error}", writer.tool, trace.name));
        assert!(
            written == trace.bytes,
            "{}: {} differs from its committed trace",
            writer.tool,
            trace.name
        );
    }
}

#[test]
fn a_read_trace_that_is_no_json_or_absent_exits_1_as_unreadable() {
    let words = json::parse("no json\n").expect_err("the text is no JSON");
    for writer in [BASE, DEEP, &WRITERS[3]] {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let quint = stand_in(&scratch.0, writer, &output, |_| "no json\n".into());
        let result = write_traces(writer, &quint, &output);
        assert_eq!(result.status.code(), Some(1), "{}", writer.tool);
        let first = writer.recipes[0];
        let line = if writer.model == "read" {
            format!("read_fixtures: {first}: the trace is unreadable: {words}\n")
        } else {
            let file = output.join(format!("{first}.itf.json"));
            format!("{}: {}: {words}\n", writer.tool, file.display())
        };
        assert_eq!(stderr(&result), line, "{}", writer.tool);
        assert!(!output.join(writer.recipes[1]).exists(), "{}", writer.tool);
    }
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let silent = scratch.0.join("silent");
    write_script(&silent, "#!/bin/sh\nexit 0\n");
    let result = write_traces(BASE, &silent, &output);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        stderr(&result),
        "read_fixtures: complete: the trace is unreadable: No such file or directory (os error 2)\n"
    );
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let bytes = scratch.0.join("bytes");
    write_script(
        &bytes,
        "#!/bin/sh\nfor out in \"$@\"; do :; done\nprintf '\\377' > \"$out\"\n",
    );
    let words = String::from_utf8(vec![0xff]).expect_err("the byte is no UTF-8");
    let result = write_traces(BASE, &bytes, &output);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        stderr(&result),
        format!("read_fixtures: complete: the trace is unreadable: {words}\n")
    );
    assert_eq!(
        fs::read(output.join("complete.itf.json")).expect("Quint's bytes stay"),
        [0xff]
    );
}

#[test]
fn the_deep_flag_twice_or_by_a_prefix_writes_the_deep_traces_and_a_value_exits_2() {
    for flags in [&["--deep", "--deep"][..], &["--de"], &["--d"]] {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let quint = stand_in(&scratch.0, DEEP, &output, reply);
        let mut args: Vec<&OsStr> = vec![
            "--quint".as_ref(),
            quint.as_os_str(),
            "--output".as_ref(),
            output.as_os_str(),
        ];
        args.extend(flags.iter().map(OsStr::new));
        let result = run(DEEP.tool, &args);
        assert_eq!(
            result.status.code(),
            Some(0),
            "{flags:?}: {}",
            stderr(&result)
        );
        assert_written(DEEP, &output);
    }
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let args: [&OsStr; 5] = [
        "--quint".as_ref(),
        "quint".as_ref(),
        "--output".as_ref(),
        output.as_os_str(),
        "--deep=x".as_ref(),
    ];
    let result = run(DEEP.tool, &args);
    assert_eq!(result.status.code(), Some(2));
    assert!(result.stdout.is_empty());
    assert_eq!(
        stderr(&result),
        "usage: read_fixtures [-h] --quint QUINT --output OUTPUT [--deep]\n\
         read_fixtures: error: argument --deep: ignored explicit argument 'x'\n"
    );
    assert!(!output.exists());
}

#[test]
fn the_read_writers_help_names_the_deep_flag() {
    let result = run("read_fixtures", &["--help".as_ref()]);
    assert_eq!(result.status.code(), Some(0));
    assert!(result.stderr.is_empty());
    let stdout = std::str::from_utf8(&result.stdout).expect("the help is UTF-8");
    let (usage, rest) = stdout.split_once('\n').expect("the help holds lines");
    assert_eq!(
        usage,
        "usage: read_fixtures [-h] --quint QUINT --output OUTPUT [--deep]"
    );
    assert!(
        rest.ends_with(
            "\noptional arguments:\n  -h, --help       show this help message and exit\n  --quint QUINT\n  \
             --output OUTPUT\n  --deep           write the deep instance's traces\n"
        ),
        "{stdout}"
    );
}

#[test]
fn a_deep_run_behind_a_base_run_exits_1_at_its_first_trace() {
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let base = stand_in(&scratch.0.join("base"), BASE, &output, reply);
    let result = write_traces(BASE, &base, &output);
    assert_eq!(result.status.code(), Some(0), "{}", stderr(&result));
    let deep = stand_in(&scratch.0.join("deep"), DEEP, &output, reply);
    let result = write_traces(DEEP, &deep, &output);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        stderr(&result),
        format!(
            "read_fixtures: {}: File exists (os error 17)\n",
            output.join("complete").display()
        )
    );
    assert_written(BASE, &output);
    assert!(
        !scratch.0.join("deep/replies/calls").exists(),
        "the refused deep run starts no Quint"
    );
    for name in [
        "handed_full",
        "walk_a",
        "handed_full.itf.json",
        "walk_a.itf.json",
    ] {
        assert!(!output.join(name).exists(), "{name}");
    }
    let entries = fs::read_dir(&output).expect("the output lists").count();
    assert_eq!(entries, 2 * BASE.count, "the base run's entries alone");
}

#[test]
fn every_read_case_binds_its_records_steps_and_instance_and_holds_its_action() {
    for writer in [BASE, DEEP] {
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let quint = stand_in(&scratch.0, writer, &output, reply);
        let result = write_traces(writer, &quint, &output);
        assert_eq!(result.status.code(), Some(0), "{}", stderr(&result));
        let mut bounds = Vec::new();
        for trace in committed(writer) {
            let record = object(object(trace.data.get("#meta"), "#meta").get("read"), "read");
            let count = |key: &str| match record.get(key) {
                Some(Value::Integer(count)) => count.to_string(),
                other => panic!("{}: {key} is {other:?}", trace.name),
            };
            let directed = matches!(record.get("recipe"), Some(Value::Array(r)) if !r.is_empty());
            let action = match (directed, writer.step()) {
                (true, _) => "  action recipe = any {\n",
                (false, "walk") => "  action walk = {\n",
                (false, _) => "",
            };
            let head = format!(
                "module readCase {{\n  import read(BOUND = {}, COMMANDS = {}, AHEAD = {}).* from \"./read\"\n{action}",
                count("steps"),
                count("commands"),
                count("ahead")
            );
            let case = fs::read_to_string(output.join(&trace.name).join("case.qnt"))
                .expect("case.qnt reads");
            assert!(case.starts_with(&head), "{}: {case}", trace.name);
            assert_eq!(
                case.contains("action walk"),
                action.contains("walk"),
                "{}",
                trace.name
            );
            assert_eq!(case.contains("action recipe"), directed, "{}", trace.name);
            if directed {
                let Some(Value::Array(recorded)) = record.get("recipe") else {
                    panic!("{}: the record holds a recipe", trace.name)
                };
                let recorded: Vec<&str> = recorded
                    .iter()
                    .map(|action| text(Some(action), "an action"))
                    .collect();
                assert_eq!(turns(&case), recorded, "{}", trace.name);
            }
            bounds.push(count("steps"));
        }
        assert_eq!(bounds.len(), writer.count);
        assert!(
            bounds.iter().any(|bound| bound != "10"),
            "a bound other than the default"
        );
    }
}

/// `turns` returns the action that `action recipe` of `case` assigns to each turn, in turn order. The block
/// is the module's last item, and each of its lines is one branch that names its turns and its action. The
/// turn numbers form a contiguous range starting at 0, and each number appears exactly once.
fn turns(case: &str) -> Vec<String> {
    let (_, block) = case
        .split_once("  action recipe = any {\n")
        .expect("the case holds action recipe");
    let (branches, rest) = block.split_once("  }\n").expect("the recipe block closes");
    assert_eq!(rest, "}\n", "the recipe block ends the module: {case}");
    let mut actions = BTreeMap::new();
    for branch in branches.lines() {
        let (set, action) = branch
            .strip_prefix("    all { Set(")
            .and_then(|branch| branch.strip_suffix(" },"))
            .and_then(|branch| branch.split_once(").contains(turn), "))
            .unwrap_or_else(|| panic!("a branch names its turns and its action: {branch}"));
        for turn in set.split(", ") {
            let turn: usize = turn
                .parse()
                .unwrap_or_else(|_| panic!("a turn is a count: {branch}"));
            let taken = actions.insert(turn, action.to_owned());
            assert!(taken.is_none(), "turn {turn} takes one action: {case}");
        }
    }
    assert!(
        actions.keys().copied().eq(0..actions.len()),
        "the turns are 0 to the last, each once: {case}"
    );
    actions.into_values().collect()
}

#[test]
fn a_read_trace_one_state_short_or_long_exits_1_at_that_trace_and_keeps_the_reply() {
    for writer in [BASE, DEEP] {
        for long in [false, true] {
            let scratch = Scratch::new("test");
            let output = scratch.0.join("out");
            let second = writer.recipes[1];
            let quint = stand_in(&scratch.0, writer, &output, |trace| {
                let mut data = parsed(&reply(trace));
                if trace.name == second
                    && let Some(Value::Array(states)) = data.get_mut("states")
                {
                    let last = states.pop().expect("a trace has states");
                    if long {
                        states.extend([last.clone(), last.clone()]);
                    }
                }
                json::text(&Value::Object(data))
            });
            let result = write_traces(writer, &quint, &output);
            assert_eq!(result.status.code(), Some(1), "{long}");
            assert_eq!(
                stderr(&result),
                format!("read_fixtures: {second}: the trace stopped before its final action\n")
            );
            let first = committed_trace(writer, writer.recipes[0]);
            let kept =
                fs::read(output.join(format!("{}.itf.json", first.name))).expect("the first stays");
            assert!(kept == first.bytes, "the first trace is complete");
            assert_eq!(
                fs::read(output.join(format!("{second}.itf.json"))).expect("the reply stays"),
                fs::read(scratch.0.join(format!("replies/{second}.reply")))
                    .expect("the reply reads")
            );
            assert!(!output.join(writer.recipes[2]).exists());
        }
    }
}

const KEYOPS_STAND_IN: &str = r#"#!/bin/sh
set -eu
name=${PWD##*/}
for out do :; done
printf '%s\0' "$@" > "$KEYOPS_CALLS/$name"
echo "stand-in: writing $name"
case $KEYOPS_MODE:$name in
  short:replace) printf '{"states":[]}\n' > "$out" ;;
  malformed:replace) printf 'broken JSON\n' > "$out" ;;
  missing:replace) ;;
  nonzero:replace) exit 7 ;;
  deadline:replace) exec sleep 75 ;;
  *) cat "$KEYOPS_TRACES/$name.itf.json" > "$out" ;;
esac
"#;

fn keyops_writer_rows(record: &Value) -> Result<&[Value], &'static str> {
    let doc = object(Some(record), "recording");
    let header = object(doc.get("recorded"), "recording header");
    for (field, expected) in [
        ("commit", "7592e8ab22ec6810fe3fce64e2ad1d23224842c1"),
        ("blob", "af881482c7dc6110d238c06469f39a79ceaf4c50"),
        ("python", "3.9.25"),
        (
            "command",
            "LC_ALL=C.UTF-8 python3 -I -B -c \"$WRITER_RECORDER\"",
        ),
    ] {
        if header.get(field) != Some(&Value::String(expected.into())) {
            return Err("writer recording provenance differs");
        }
    }
    let Some(Value::Array(rows)) = doc.get("runs") else {
        return Err("writer rows missing");
    };
    let names = rows
        .iter()
        .map(|row| text(object(Some(row), "run").get("mode"), "mode"));
    if !names.eq([
        "success",
        "no-output-argument",
        "short",
        "malformed",
        "missing",
        "taken-directory",
        "nonzero",
        "deadline",
    ]) {
        return Err("writer modes differ from the recorded corpus");
    }
    Ok(rows)
}

fn keyops_exit(result: &Output, wanted: &Value) -> Result<(), &'static str> {
    let code = json::parse(
        &result
            .status
            .code()
            .ok_or("writer ended on a signal")?
            .to_string(),
    )
    .unwrap();
    if &code != wanted {
        return Err("writer exit differs");
    }
    Ok(())
}

fn keyops_written(output: &Path) -> std::collections::BTreeMap<String, String> {
    let mut result = std::collections::BTreeMap::new();
    let dirs = match fs::read_dir(output) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return result,
        Err(error) => panic!("{}: {error}", output.display()),
    };
    let mut record = |file: PathBuf| {
        let path = file.strip_prefix(output).unwrap().to_str().unwrap();
        let contents = fs::read(&file).unwrap();
        result.insert(
            path.to_owned(),
            kestrike_tools::python::hexdigest(&contents),
        );
    };
    for entry in dirs {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            for file in fs::read_dir(entry.path()).unwrap() {
                record(file.unwrap().path());
            }
        } else {
            record(entry.path());
        }
    }
    result
}

fn keyops_refusal(mode: &str, recorded: &str) -> String {
    let os = |number| io::Error::from_raw_os_error(number);
    match mode {
        "success" => recorded.into(),
        "no-output-argument" => format!(
            "usage: keyops_fixtures [-h] --quint QUINT --output OUTPUT\nkeyops_fixtures: error: {recorded}\n"
        ),
        "short" => format!("keyops_fixtures: {recorded}\n"),
        "malformed" => format!(
            "keyops_fixtures: {}: {}\n",
            recorded.split_once(": Expecting value").unwrap().0,
            json::parse("broken JSON\n").unwrap_err()
        ),
        "missing" => format!(
            "keyops_fixtures: {}<output>/replace.itf.json: {}\n",
            recorded.split_once("[Errno 2]").unwrap().0,
            os(libc::ENOENT)
        ),
        "taken-directory" => format!("keyops_fixtures: <output>/replace: {}\n", os(libc::EEXIST)),
        "nonzero" => {
            assert!(recorded.ends_with("returned non-zero exit status 7."));
            "keyops_fixtures: replace: Quint ended with exit status: 7\n".into()
        }
        "deadline" => {
            let (_, seconds) = recorded.rsplit_once("timed out after ").unwrap();
            let seconds: f64 = seconds.strip_suffix(" seconds").unwrap().parse().unwrap();
            assert!((59.9..=60.0).contains(&seconds));
            "keyops_fixtures: replace: Quint ran past 60 seconds and was sent SIGKILL\n".into()
        }
        _ => panic!("unknown mode {mode}"),
    }
}

#[test]
fn keyops_writer_replays_all_recorded_exits_calls_and_files() {
    let doc = json::parse_unique(include_str!(
        "../src/quint_check/keyops_writer_recorded.json"
    ))
    .unwrap();
    let rows = keyops_writer_rows(&doc).unwrap();
    let writer = WRITERS
        .iter()
        .find(|writer| writer.tool == "keyops_fixtures")
        .unwrap();
    let mut executed = 0;
    for row in rows {
        let row = object(Some(row), "run row");
        let mode = text(row.get("mode"), "mode");
        let scratch = Scratch::new("test");
        let output = scratch.0.join("out");
        let calls = scratch.0.join("calls");
        fs::create_dir(&calls).unwrap();
        if mode == "taken-directory" {
            fs::create_dir_all(output.join("replace")).unwrap();
        }
        let quint = scratch.0.join("quint");
        write_script(&quint, KEYOPS_STAND_IN);
        let mut command = Command::new(BINARY);
        command
            .arg(top())
            .arg(writer.tool)
            .arg("--quint")
            .arg(quint)
            .env("KEYOPS_TRACES", top().join(writer.fixtures))
            .env("KEYOPS_CALLS", &calls)
            .env("KEYOPS_MODE", mode);
        if mode != "no-output-argument" {
            command.arg("--output").arg(&output);
        }
        let result = command.output().unwrap();
        executed += 1;
        let wanted_exit = row.get("exit").unwrap();
        keyops_exit(&result, wanted_exit)
            .unwrap_or_else(|error| panic!("{mode}: {error}: {}", stderr(&result)));
        let plant = json::parse(if mode == "success" { "1" } else { "0" }).unwrap();
        assert_eq!(
            keyops_exit(&result, &plant),
            Err("writer exit differs"),
            "{mode}"
        );
        assert_eq!(
            result.stdout,
            text(row.get("stdout"), "stdout").as_bytes(),
            "{mode}"
        );
        let wanted = keyops_refusal(mode, text(row.get("stderr_last"), "refusal"));
        assert_eq!(
            stderr(&result).replace(output.to_str().unwrap(), "<output>"),
            wanted,
            "{mode}"
        );
        let Some(Value::Array(wanted_calls)) = row.get("calls") else {
            panic!("expected calls")
        };
        assert_eq!(
            fs::read_dir(&calls).unwrap().count(),
            wanted_calls.len(),
            "{mode}"
        );
        for call in wanted_calls {
            let Value::Array(pair) = call else {
                panic!("expected call pair")
            };
            let [name, Value::Array(args)] = pair.as_slice() else {
                panic!("expected name and argv")
            };
            let name = text(Some(name), "trace name");
            let got = fs::read_to_string(calls.join(name)).unwrap();
            let wanted: String = args
                .iter()
                .map(|arg| {
                    format!(
                        "{}\0",
                        text(Some(arg), "argument").replace("<output>/", "../")
                    )
                })
                .collect();
            assert_eq!(got, wanted, "{mode}/{name}");
        }
        let files: std::collections::BTreeMap<_, _> = object(row.get("files"), "written files")
            .iter()
            .map(|(path, digest)| {
                (
                    path.to_str().unwrap().to_owned(),
                    text(Some(digest), "digest").to_owned(),
                )
            })
            .collect();
        assert_eq!(keyops_written(&output), files, "{mode}");
        if mode == "no-output-argument" {
            assert!(!output.exists());
        } else if mode == "taken-directory" {
            assert!(output.join("replace").is_dir());
        }
    }
    assert_eq!(executed, 8);
}

#[test]
fn keyops_writer_replay_rejects_missing_rows_and_a_changed_source_blob() {
    let recorded = include_str!("../src/quint_check/keyops_writer_recorded.json");
    let wrong_blob = recorded.replacen(
        "af881482c7dc6110d238c06469f39a79ceaf4c50",
        "0f881482c7dc6110d238c06469f39a79ceaf4c50",
        1,
    );
    let doc = json::parse_unique(&wrong_blob).unwrap();
    assert_eq!(
        keyops_writer_rows(&doc),
        Err("writer recording provenance differs")
    );
    let Value::Object(mut doc) = json::parse_unique(recorded).unwrap() else {
        panic!("expected record")
    };
    let Some(Value::Array(rows)) = doc.get_mut("runs") else {
        panic!("expected runs")
    };
    let mut zero = rows.clone();
    zero.clear();
    rows.pop().unwrap();
    assert_eq!(
        keyops_writer_rows(&Value::Object(doc.clone())),
        Err("writer modes differ from the recorded corpus")
    );
    doc.insert("runs", Value::Array(zero));
    assert_eq!(
        keyops_writer_rows(&Value::Object(doc)),
        Err("writer modes differ from the recorded corpus")
    );
}
