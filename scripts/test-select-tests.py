#!/usr/bin/env python3
"""Exercise select-tests.py on harness output seeded from real invocations."""

import contextlib
import copy
import functools
import importlib.util
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
import unittest.mock
from collections import Counter
from datetime import date
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts/select-tests.py"
SPEC = importlib.util.spec_from_file_location("select_tests", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
select_tests = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(select_tests)
RECEIPTS_SPEC = importlib.util.spec_from_file_location("verify_receipts", ROOT / "scripts/verify-receipts.py")
assert RECEIPTS_SPEC is not None and RECEIPTS_SPEC.loader is not None
RECEIPTS = importlib.util.module_from_spec(RECEIPTS_SPEC)
RECEIPTS_SPEC.loader.exec_module(RECEIPTS)
try:
    COMMITTED = json.loads((ROOT / "scripts/test-inventory.json").read_text())
    REGISTRY = json.loads((ROOT / "scripts/test-registry.json").read_text())
    CATALOG = json.loads((ROOT / "verification/obligations.json").read_text())
    INVENTORY = select_tests.load_inventory(select_tests.INVENTORY)
except (OSError, ValueError, select_tests.Refusal) as error:
    raise SystemExit(f"test-select-tests: unreadable inventory, registry or catalog: {error}") from error

IGNORE_ATTRIBUTE = re.compile(
    r'#\[ignore\s*=\s*"((?:[^"\\]|\\.)*)"\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)'
)
MIRI_IGNORE_ATTRIBUTE = re.compile(
    r'#\[cfg_attr\(\s*miri,\s*ignore\s*=\s*"((?:[^"\\]|\\.)*)"\s*,?\s*\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)'
)
MIRI_HEADER = "     Running unittests src/lib.rs (/tmp/miri-target/miri/x86_64-unknown-linux-gnu/debug/deps/kestrike-2d37337a438c04e5)"

LOOM_HEADER = "     Running unittests src/lib.rs (/tmp/loom-target/release/deps/kestrike-9b91aa9cade47514)"
CREDIT_MODEL_TESTS = len(INVENTORY["loom"]["credit_model"]["tests"])
LOOM_SUMMARY = (f"test result: ok. {CREDIT_MODEL_TESTS} passed; 0 failed; 0 ignored; 0 measured; 1484 filtered out; "
                "finished in 0.79s")
ORDINARY_HEADER = "     Running unittests src/lib.rs (target/debug/deps/kestrike-b42c7cc1393e6040)"
REQUIRED = INVENTORY["ordinary"]["kestrike"]["required"]["kestrike"]
UNRELATED = [
    "bind::binder_tests::a_bind_that_dies_midway_leaves_a_record_release_restores",
    "storage::writable_tests::with_reads_holding_every_read_slot_a_fill_still_publishes",
]
MODULE_WITNESSES = [
    "net::oracle_endpoint_tests::a_failed_owner_keeps_its_custody_while_a_healthy_owner_serves",
    "oracle::custody_tests::a_cancel_keeps_storage_custody_until_the_exact_terminal",
    "storage::oracle_custody_tests::a_buffer_freed_at_the_cancel_fails_the_live_count",
]
ORDINARY_RUNNABLE = UNRELATED + REQUIRED["tests"] + [name for name in MODULE_WITNESSES if name not in REQUIRED["tests"]]
WORKER_HEADER = "     Running src/worker.rs (target/debug/deps/sim_worker-0123abcd)"
WORKER_REQUIRED = INVENTORY["ordinary"]["kestrike"]["required"]["sim_worker"]
WORKER_CASES = WORKER_REQUIRED["tests"] + ["worker::the_protocol_reports_failures_and_refusals"]
WORKER_IGNORED = INVENTORY["ordinary"]["kestrike"]["ignored"]["sim_worker"]
ORDINARY_IGNORED = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
ASAN_IGNORED = INVENTORY["asan"]["ignored"]["kestrike"]
ASAN_NET_IGNORED = INVENTORY["asan"]["ignored"]["net_unit"]
ASAN_FAILOVER_IGNORED = INVENTORY["asan"]["ignored"]["failover_unit"]
NET_UNIT_HEADER = "     Running src/net_unit.rs (target/debug/deps/net_unit-89abcdef)"
QUALIFIED_HEADERS = {"campaigns": WORKER_HEADER, "long-run": WORKER_HEADER, "search": NET_UNIT_HEADER, "search-nightly": NET_UNIT_HEADER,
                     "isa-x86-64": ORDINARY_HEADER, "isa-aarch64": ORDINARY_HEADER}
SEARCH_LISTED = UNRELATED + ["net::serve_search_tests::the_shallow_search_exhausts_its_bound"]
SEARCH_IGNORED = INVENTORY["ordinary"]["kestrike"]["ignored"]["net_unit"]
CAMPAIGNS = select_tests.selection_of(INVENTORY["qualified"]["campaigns"])
QUALIFIED_LISTED = {
    "campaigns": CAMPAIGNS + WORKER_IGNORED, "long-run": WORKER_CASES + WORKER_IGNORED,
    "search": SEARCH_LISTED + SEARCH_IGNORED, "search-nightly": SEARCH_LISTED + SEARCH_IGNORED,
    **{lane: UNRELATED + select_tests.selection_of(INVENTORY["qualified"][lane]) + ORDINARY_IGNORED for lane in ("isa-x86-64", "isa-aarch64")},
}
QUALIFIED_IGNORED = {"campaigns": WORKER_IGNORED, "long-run": WORKER_IGNORED, "search": SEARCH_IGNORED, "search-nightly": SEARCH_IGNORED,
                     "isa-x86-64": ORDINARY_IGNORED, "isa-aarch64": ORDINARY_IGNORED}
X86_HMAC = "x86_64 avx512f=true avx512bw=true vpclmulqdq=true"
# The run identities of the warm-cycle seeds 1 to 16, as the long-run case prints them.
WARM_CYCLE_IDENTITIES = ["f437f622cbdab38c", "c0ddcf29cfa9ccf5", "cd4a8ecb45591738", "f5d0e913be2b17c5", "f9a96b18bdbc8885", "3c389ac1bd5232f8", "1f78180355903527", "61195ea60eea35dd", "e6d55169e934cd4b", "e254a05032eb110f", "1b65f768eea78011", "a7e8571646ff0d0f", "e54340cc524948a3", "fb7ab2d68c9c6af8", "88753fc9e1f4d728", "2de7dfcabcea0290"]
SLOT_REUSE_IDENTITIES = ["9f73e8a4174670b8", "2eb9a2d95cd8b653", "627f4eee90d30434", "f3d618f882832f57", "7b470cb45f657604", "4ef8c7f33c92e693", "4423bb6fc94b545d", "606fb58a89cccff3", "d6287e173ee6500e", "9089cbdc6c434b82", "7a2c58732c836eed", "b124dba9b8cc5003", "8498278e23e247f7", "a0529f2e9fea1df9", "e404933ae5655daf", "a423cbfbe0581788"]
# The situations the fleet scenario catalog's runs reach, as its long-run case names them.
FLEET_SITUATIONS = (
    "attach-deferred", "attach-reclaimed", "az-acknowledged", "az-deposed", "az-down", "az-restarts",
    "az-volumes-retained", "census-at-cap", "census-lists-every-shard", "census-write-refused-condition",
    "cold-start", "crash-cell", "deposed-fenced", "deposed-offered", "designated-host-recovered",
    "detach-requested", "device-failure-hold", "displaced-volume-stranded", "duty-acknowledged", "duty-store-fault",
    "ends-under-zone-hold", "enrollment-held", "fault-healed", "fence-before-admission-checked",
    "first-owner-request", "first-recovery-request", "first-restart-request", "first-takeover-request",
    "five-designations", "flips", "fresh-host-designated", "fresh-hosts", "handoff-committed", "held-object-missed",
    "held-page-write-stopped", "hit-during-store-fault", "hit-during-store-outage", "hold-latched",
    "hold-latched-at-create", "hold-released", "host-losses", "latency-deferred-ack", "latency-deferred-tick",
    "leftover-entries-ended", "leftover-instances-detached", "leftover-pairs-dropped",
    "lineage-restart-after-unknown-cas", "load-while-serving-own-shard", "partition-lost", "plane-outage-tick",
    "quorum-unreachable", "rebumped-after-unknown", "redesignated-attached-host", "reenrolled", "refused-full",
    "regression-alarm-reported", "regression-rerun", "regression-withdrawn", "release-planned", "repair-demand",
    "repaired-after-heal", "rerun-after-refused-read", "rerun-after-refused-records", "reservation-conflict",
    "restart-after-heal", "restart-after-stall", "restart-deferred", "restart-refused-in-store-fault",
    "restart-regressed", "retaken-after-repeated-nomination", "retirement-requested", "return-after-commit",
    "return-before-commit", "second-reconciler-after-loss", "self-suspect-blockers", "silent-past-the-window",
    "slot-moved-inside-designation", "stale-designation-refused", "stall-with-no-takeover", "standby-past-target",
    "standby-replaced", "standby-takeover-after-held-restart", "standby-wait-after-lost-cas",
    "store-unavailable-blocker", "successor-stopped-after-preempt", "successor-stopped-before-preempt",
    "takeover-after-heal", "takeover-deferred", "takeover-during-plane-outage", "takeover-hosts",
    "takeover-refused-in-store-outage", "takeovers", "takeovers-of-stalled-shard", "target-lineage-served",
    "target-parked", "third-host", "ticks-after-settle", "two-loads-on-one-host", "unknown-page-commit",
    "unknown-page-reread", "unknown-store-result-reported", "unknown-takeover-cas", "veto",
    "volume-impaired-blocker", "volume-lost", "volume-stalled", "warm-after-stall", "withdrawn",
)
FLEET_SCENARIOS_ROW = next(row for row in INVENTORY["qualified"]["long-run"]["rows"] if row["id"] == "fleet-scenarios")
FLEET_JUDGED = {name: group for group in FLEET_SCENARIOS_ROW["judged"] for name in group["scenarios"]}
# The outcome a run line of each hostile catalog entry carries, from its profile to its reached situations: the verdicts
# the row's hostile table names for it, in their order, each with the word its run prints, and the credit and the
# count of situations the table declares. Every verdict of a store-kill run passes; the foreign registrant's run fails
# `volume kept` by its credit and passes every other verdict its line names.
FLEET_FLIP = "FAIL [a recovery requested a flip with no volume lost] at 1 requests"
FLEET_FOREIGN_WORDS = {"volume kept": FLEET_FLIP}
FLEET_HOSTILE = {
    name: f"profile {outcome['profile']}: "
          + "; ".join(f"{verdict} {FLEET_FOREIGN_WORDS.get(verdict, 'pass') if name == 'foreign' else 'pass'}"
                      for verdict in outcome["verdicts"])
          + f"; credit {outcome['credit']}; situations {outcome['situations']} of {outcome['situations']}"
    for name, outcome in FLEET_SCENARIOS_ROW["hostile"].items()
}
# The zone rule's failure as a run line carries it.
FLEET_ZONE_WRITE = ("FAIL [a zone with every host stopped took a shard-record or receipt commit, a volume-record commit other than "
                    "one non-role entry's end, or a create, attach or detach request] at 3 writes, 0 provider calls, [0, 0, 0] requests")
# Every run the catalog's long-run case prints: the row's members, and each hostile entry on roots 1 to 16.
FLEET_SCENARIO_KEYS = list(dict.fromkeys([
    *FLEET_SCENARIOS_ROW["members"],
    *(f"{name} root {root}" for name in FLEET_HOSTILE for root in range(1, 17)),
]))


def fleet_reach(key):
    """The count of situations the run of `key` requires, as the row's tables declare it."""
    name = key.rsplit(" root ", 1)[0]
    return (FLEET_SCENARIOS_ROW["hostile"].get(name) or FLEET_JUDGED[name])["situations"]


def fleet_scenario_line(key):
    """The run line of `key`: a hostile entry's declared outcome, or a legal pass of its scenario's judged verdicts,
    with every required situation reached."""
    name = key.rsplit(" root ", 1)[0]
    if name in FLEET_HOSTILE:
        outcome = FLEET_HOSTILE[name]
    else:
        verdicts = "; ".join(f"{verdict} pass" for verdict in FLEET_JUDGED[name]["verdicts"])
        outcome = f"profile legal: {verdicts}; credit pass; situations {fleet_reach(key)} of {fleet_reach(key)}"
    return f"fleet: scenario {key} {outcome}; identity {'f1' * 8}"


# The fault kinds the fleet's drawn cycles compose, as the long-run case names them.
FLEET_CYCLE_KINDS = ("host-restart", "host-loss", "host-pause", "host-isolation", "device-stall", "reconciler-store-outage",
                     "reconciler-store-latency", "duty-store-outage", "duty-store-latency", "control-plane-outage", "zone-loss",
                     "host-restart-unknown-reply", "reconciler-crash", "link-drop", "volume-impaired", "volume-loss-released")
# The fault kinds the fleet's drawn cycles compose, as the long-run case names them, with their counts over the eight roots;
# they sum to one kind a round, 16 rounds a root.
FLEET_CYCLE_COUNTS = (10, 12, 5, 8, 12, 6, 10, 8, 10, 8, 8, 4, 4, 10, 12, 1)


def fleet_row(inventory, name):
    """The long-run lane's row `name` of `inventory`."""
    return next(row for row in inventory["qualified"]["long-run"]["rows"] if row["id"] == name)


def fleet_scenario_lines():
    """The catalog's lines on a passing run: every run line and the closing lines, whose count line counts the legal and
    hostile run lines and whose situations line sums the situations they reached."""
    hostile = sum(key.rsplit(" root ", 1)[0] in FLEET_HOSTILE for key in FLEET_SCENARIO_KEYS)
    first = sum(map(fleet_reach, FLEET_SCENARIO_KEYS)) - 16 * (len(FLEET_SITUATIONS) - 1)
    return [
        *map(fleet_scenario_line, FLEET_SCENARIO_KEYS),
        f"fleet: scenarios: {len(FLEET_SCENARIO_KEYS) - hostile} legal runs passed and {hostile} hostile runs ended in their required "
        "outcome on roots 1 to 16, each replayed to an equal report",
        "fleet: situations reached: " + ", ".join(f"{name} {16 if at else first}" for at, name in enumerate(FLEET_SITUATIONS)),
        "fleet: 122 scenario digests of root 1 reported alike by two fresh processes",
    ]


# Each row's lines as the worker and the search print them on a passing run.
ROW_LINES = {
    "worker-campaigns": [
        f"bundle: {'07' * 32} recorded alike by two fresh processes, complete pass with every obligation fired",
        f"bundle: contended digest {'c0' * 32} recorded alike by two fresh processes and replayed in a third, reaching every chaos point",
        "replay: the planted bundle reproduced in fresh processes; its regression of 28 kept steps reproduced Bytes in another",
        "replay: the acked bundle reproduced in fresh processes; its regression of 29 kept steps reproduced History in another",
        "replay: the corrupted bundle reproduced in fresh processes; its regression of 40 kept steps reproduced Bytes in another",
        "replay: the panicking bundle reduced under its panic in fresh processes; its regression of 28 kept steps reruns to the "
        "run panicked at crates/kestrike/src/net/world_tests.rs:1806:13: a planted panic once the upload published",
        "vocabulary: the old planted bundle decodes 7 declared and 37 carried action codes to their kinds, a complete violation of Bytes",
        "explore: the composed-bounded tree of 5 leaves explored alike in two fresh processes",
        f"cluster: cluster-broad digest {'5c' * 32} recorded alike in two fresh processes and replayed in a third",
        f"session: 3 windows committed and replayed alike by fresh processes, chain {'1e' * 32}",
    ],
    "history-cohorts": [f"cohort: {name} digest {'8d' * 32} ended as declared and replayed in a fresh process"
                        for name in INVENTORY["qualified"]["campaigns"]["rows"][1]["members"]],
    "serve-search-shallow": ["serve-search-shallow: Exhaustive Totals { alphabet: 12, states: 15494, transitions: 34361, "
                             "high_water: 56, memory: 87373319, depth: 5 }"],
    "serve-search-nightly": ["serve-search-nightly: Exhaustive Totals { alphabet: 12, states: 128171, transitions: 305447, "
                             "high_water: 69, memory: 746684190, depth: 6 }"],
    "serve-search-prefinal-ack": ["serve-search-prefinal-ack: Exhaustive Totals { alphabet: 12, states: 70576, transitions: "
                                  "176333, high_water: 87, memory: 455836145, depth: 5 } witnesses: "
                                  "ef-09-completed-held-release ef-09-prefinal-ack-complete"],
    "serve-search-completed-held": ["serve-search-completed-held: Exhaustive Totals { alphabet: 12, states: 30563, transitions: "
                                    "77544, high_water: 72, memory: 206654743, depth: 5 } witnesses: "
                                    "ef-09-completed-held-release ef-09-prefinal-ack-complete"],
    "serve-search-pressed": ["serve-search-pressed: Exhaustive Totals { alphabet: 9, states: 126827, transitions: 349995, "
                             "high_water: 60, memory: 817621270, depth: 7 } activations: 952"],
    "long-run-gate": [
        "long-run: churn: seed 10 collide true actions 409600; 279981 of 409503 checks at the fixture occupancy; "
        "333021 units published, 5371 turnovers",
        "long-run: churn witnesses: 20 situations fired 371060 times, 33 fault members injected 186904 and affected 167405 times",
        "long-run: mixed witnesses: all 8 fired",
        "long-run: marks: device_commands 3/4, device_growth 0/0",
    ],
    "scaled-seeds": [
        *(f"scaled: units=64 slots=16 chunk=8192 reserve=2 seed {seed} collide {str(seed % 4 == 3).lower()} actions 409600: "
          "complete; 365086 of 409503 checks at the fixture occupancy, 113946 units published, 1837 turnovers" for seed in range(12)),
        "scaled: seed witnesses: 20 situations fired 4423628 times, 33 fault members injected 2217312 and affected 1803046 "
        "times; 4001045 of 4914034 checks at the fixture occupancy; lifecycle and poisoned-gate phases ran",
    ],
    "scaled-geometries": [
        *(f"scaled: units={units} slots=33 chunk={chunk} reserve={reserve} seed {seed} collide false actions 409600: complete; "
          "261969 of 409503 checks at the fixture occupancy, 372280 units published, 5909 turnovers"
          for units, chunk, reserve in ((65, 4096, 2), (129, 16384, 32)) for seed in range(12)),
        "scaled: geometry units=65 slots=33 chunk=4096 reserve=2 witnesses: reserve and fragmentation fired; "
        "4410212 of 4914033 checks at the fixture occupancy",
        "scaled: geometry units=129 slots=33 chunk=16384 reserve=32 witnesses: reserve and fragmentation fired; "
        "4089422 of 4914034 checks at the fixture occupancy",
    ],
    "warm-cycles": [
        *(f"cycles: seed {seed} cycles 32: safety pass; containment pass; retention pass; progress pass; quiescent conservation pass; "
          f"publish-aligned conservation inconclusive [no checkpoint or frontier publication follows a quiescent boundary]; "
          f"plateau inconclusive [no accepted plateau band]; identity {identity}"
          for seed, identity in enumerate(WARM_CYCLE_IDENTITIES, start=1)),
        "cycles: census: covered 4 gap 4 undecided 8 not-required 24; gaps [ProcessDeath/qualified-persistence, "
        "ProcessDeath/root-or-admission-publication, HostOrDevice/qualified-persistence, "
        "HostOrDevice/root-or-admission-publication]",
        "cycles: composed: restarts 169 takeovers 112 designated 57 interrupted 64 unknown 44 after-preempt 30 stale "
        "36 fresh-hosts 16 unauthorized 105 damaged 28 repaired 62 landings 127 chain-full 448 fills 81 invalidations "
        "279 captures 512",
        "cycles: unscored: successor checkpoint publication and consolidation; duplicate extents; both roots "
        "affected; log-full and quarantine-full; missing REMOVE and REPLACE dependencies, covered by the directed "
        "suffix histories; a delayed old-tenure write after its successor's fence; a second fresh host; a GET racing "
        "a mutation, excluded by the drain before each mutation; every row unit of the checkpoint damaged, which the "
        "warm load refuses as a whole slot; an INVALIDATE or a flip of a FILL the cycles published",
        "cycles: discovery: 16 seeds of 32 cycles, unpowered; every run passed its four verdicts and its quiescent conservation, "
        "and no run is a confirmation",
    ],
    "publishing-cycles": [
        "publishing: seed 1 cycles 8: every warm load held the published cut plus the suffix; publications 17; fills 29; removals 27; checks 96; suffix loads 7; identity 5ab696ba1ee89fca",
        "publishing: seed 2 cycles 8: every warm load held the published cut plus the suffix; publications 17; fills 29; removals 27; checks 96; suffix loads 7; identity 378c0418eced25bb",
        "publishing: seed 3 cycles 8: every warm load held the published cut plus the suffix; publications 21; fills 29; removals 27; checks 96; suffix loads 4; identity e69deda3aa09c116",
        "publishing: seed 4 cycles 8: every warm load held the published cut plus the suffix; publications 18; fills 28; removals 28; checks 96; suffix loads 7; identity 68507c078b8239c1",
        "publishing: seed 5 cycles 8: every warm load held the published cut plus the suffix; publications 21; fills 30; removals 26; checks 96; suffix loads 5; identity 3a382ca444f3ce81",
        "publishing: seed 6 cycles 8: every warm load held the published cut plus the suffix; publications 18; fills 28; removals 28; checks 96; suffix loads 5; identity 755620e688ad0083",
        "publishing: seed 7 cycles 8: every warm load held the published cut plus the suffix; publications 21; fills 28; removals 28; checks 96; suffix loads 6; identity a669ece6ceb36978",
        "publishing: seed 8 cycles 8: every warm load held the published cut plus the suffix; publications 21; fills 29; removals 27; checks 96; suffix loads 5; identity ae402d11d0c6065c",
        "publishing: seed 9 cycles 8: every warm load held the published cut plus the suffix; publications 21; fills 29; removals 27; checks 96; suffix loads 6; identity 42f9362c385f6ed6",
        "publishing: seed 10 cycles 8: every warm load held the published cut plus the suffix; publications 21; fills 29; removals 27; checks 96; suffix loads 6; identity 0b56a3a2a3982e08",
        "publishing: seed 11 cycles 8: every warm load held the published cut plus the suffix; publications 22; fills 29; removals 27; checks 96; suffix loads 6; identity 25a818c4c15dcdb5",
        "publishing: seed 12 cycles 8: every warm load held the published cut plus the suffix; publications 19; fills 28; removals 28; checks 96; suffix loads 6; identity ce0e7c48f2e7a71b",
        "publishing: seed 13 cycles 8: every warm load held the published cut plus the suffix; publications 21; fills 30; removals 26; checks 96; suffix loads 7; identity 306357ef2402290e",
        "publishing: seed 14 cycles 8: every warm load held the published cut plus the suffix; publications 21; fills 29; removals 27; checks 96; suffix loads 5; identity 171fde2ae56d245c",
        "publishing: seed 15 cycles 8: every warm load held the published cut plus the suffix; publications 22; fills 29; removals 27; checks 96; suffix loads 5; identity d2b616348cb9e6d7",
        "publishing: seed 16 cycles 8: every warm load held the published cut plus the suffix; publications 20; fills 29; removals 27; checks 96; suffix loads 5; identity f43ad7dd0185f5b0",
        "publishing: 16 seeds of 8 restarts; publications 321; fills 462; removals 434; checks 1536",
    ],
    "rolling-cycles": [
        "rolling: seed 1 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 2; slot 0; placement 4; early 2; fills 102; removals 99; checks 108; identity 73c9ef6f253323f1",
        "rolling: seed 2 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 0; slot 2; placement 4; early 2; fills 106; removals 102; checks 108; identity cac9989f212719cf",
        "rolling: seed 3 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 3; slot 1; placement 4; early 0; fills 136; removals 135; checks 108; identity 06226a81e3fcfb10",
        "rolling: seed 4 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 3; slot 3; placement 1; early 1; fills 120; removals 116; checks 108; identity d2b9417e49bc92d3",
        "rolling: seed 5 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 2; slot 2; placement 2; early 2; fills 102; removals 100; checks 108; identity 789458280012f4bb",
        "rolling: seed 6 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 2; slot 2; placement 2; early 2; fills 105; removals 102; checks 108; identity fdd623a18ec7dddd",
        "rolling: seed 7 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 1; slot 1; placement 5; early 1; fills 121; removals 117; checks 108; identity 7ee280abb871c4e2",
        "rolling: seed 8 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 1; slot 4; placement 1; early 2; fills 106; removals 105; checks 108; identity 3684bc5c5223bd1f",
        "rolling: seed 9 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 2; slot 3; placement 2; early 1; fills 119; removals 115; checks 108; identity 718720743f70b32f",
        "rolling: seed 10 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 1; slot 3; placement 1; early 3; fills 90; removals 89; checks 108; identity 000fc3231fef7e5c",
        "rolling: seed 11 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 1; slot 3; placement 1; early 3; fills 97; removals 95; checks 108; identity c16300b92d900d9f",
        "rolling: seed 12 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 2; slot 2; placement 2; early 2; fills 106; removals 107; checks 108; identity 9c6c7451c970a795",
        "rolling: seed 13 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 1; slot 4; placement 1; early 2; fills 105; removals 107; checks 108; identity de04c1d1e1637706",
        "rolling: seed 14 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 2; slot 3; placement 2; early 1; fills 115; removals 111; checks 108; identity c2fd72b039cca769",
        "rolling: seed 15 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 1; slot 2; placement 2; early 3; fills 94; removals 92; checks 108; identity 12e99220faeb3ab3",
        "rolling: seed 16 cycles 8: every tenure after a roll held every acknowledged mutation; handoff 1; slot 1; placement 3; early 3; fills 89; removals 86; checks 108; identity 83933b03f36b5d8d",
        "rolling: 16 seeds of 8 rolls; handoff 25; slot 36; placement 37; early 30; fills 1713; removals 1678; checks 1728",
    ],
    "handoff-cycles": [
        "handoff: seed 1 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 4; restarts 4; fills 36; removals 35; checks 108; identity 59d3ea764c62f61e",
        "handoff: seed 2 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 5; restarts 3; fills 33; removals 36; checks 108; identity 2bad465d22292ee2",
        "handoff: seed 3 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 7; restarts 1; fills 36; removals 34; checks 108; identity f6c832ae6c9d144b",
        "handoff: seed 4 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 4; restarts 4; fills 36; removals 35; checks 108; identity 5fcc58ac4e7de87d",
        "handoff: seed 5 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 3; restarts 5; fills 35; removals 33; checks 108; identity 97120616cee3c65f",
        "handoff: seed 6 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 3; restarts 5; fills 35; removals 32; checks 108; identity ac622e6f17b4f416",
        "handoff: seed 7 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 3; restarts 5; fills 35; removals 33; checks 108; identity dfc33fc859bc8b5a",
        "handoff: seed 8 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 4; restarts 4; fills 38; removals 35; checks 108; identity 5e5c2e12f8e4fd7a",
        "handoff: seed 9 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 5; restarts 3; fills 33; removals 34; checks 108; identity 3e735d738fef6564",
        "handoff: seed 10 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 4; restarts 4; fills 33; removals 29; checks 108; identity e230f2d068aeebdf",
        "handoff: seed 11 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 3; restarts 5; fills 37; removals 37; checks 108; identity 9c0eb72c855a6181",
        "handoff: seed 12 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 2; restarts 6; fills 37; removals 37; checks 108; identity 10a333f05efa7c87",
        "handoff: seed 13 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 3; restarts 5; fills 35; removals 32; checks 108; identity 0a20bccdbae3e520",
        "handoff: seed 14 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 2; restarts 6; fills 37; removals 39; checks 108; identity 30b8ca688971d2ca",
        "handoff: seed 15 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 4; restarts 4; fills 37; removals 36; checks 108; identity 004e8d0980edded7",
        "handoff: seed 16 cycles 8: every tenure after a planned exit held every acknowledged mutation; transfers 6; restarts 2; fills 37; removals 37; checks 108; identity b57cd57c9c490c94",
        "handoff: 16 seeds of 8 planned exits; transfers 62; restarts 66; fills 570; removals 554; checks 1728",
    ],
    "fleet-replay": [
        *(f"fleet: pinned {member}: credit pass; digest {'f1' * 32}"
          for member in ("six root 1", "six root 2", "dense root 1", "dense root 2", "host-loss root 1", "host-loss root 2",
                         "restart-unknown-lost root 2", "takeover-cas-unknown-lost root 2",
                         "wave root 2", "planned-handoff root 2", "crash-table root 1")),
        "fleet: 11 pinned digests reported alike by two fresh processes",
    ],
    "fleet-roots": [
        *(f"fleet: root {root} hosts {hosts} shards {shards}: one owner per tenure pass; volume kept pass; retained set pass; "
          f"settle or blocker pass; host share pass; untouched shards pass; credit pass; identity {'f1' * 8}"
          for hosts, shards in ((6, 6), (4, 8)) for root in range(1, 17)),
        "fleet: roots: 32 runs passed, 0 takeovers, settle at most 19 of 64 rounds",
    ],
    "fleet-scenarios": fleet_scenario_lines(),
    "fleet-cycles": [
        *(f"fleet: cycles root {root} profile legal: one owner per tenure pass; volume kept pass; retained set pass; settle or "
          f"blocker pass; host share pass; untouched shards "
          f"{'pass' if root == 8 else 'unrun [a request to an untouched shard was not served before the recovering session was active]'}; "
          f"census cap pass; fence before admission pass; credit pass; situations 8 of 8; identity {'f1' * 8}" for root in range(1, 9)),
        "fleet: cycles census: covered 2 gap 0 undecided 8 not-required 30; gaps []",
        "fleet: cycles composed: " + ", ".join(f"{kind} {FLEET_CYCLE_COUNTS[at]}" for at, kind in enumerate(FLEET_CYCLE_KINDS)),
        "fleet: cycles: 8 runs of 16 rounds passed and replayed; boundary samples 2153 conserved; crashes 72; owner changes 80; "
        "untouched shards passed in 1 runs; boundary controls failed by name",
    ],
    "fleet-cycles-delay": [
        *(f"fleet: cycles-delay root {root}: credit pass; link delays 1; delayed rounds 40 messages 120; rounds by delay [40]; "
          f"identity {'f1' * 8}" for root in range(1, 5)),
        "fleet: cycles-delay: 4 runs of 16 rounds under link delays passed and replayed; link delays 4; delayed rounds 160; "
        "messages sent under a delay 480",
    ],
    "fleet-cycles-errors": [
        *(f"fleet: cycles-errors root {root}: credit pass; error windows 1; failed commands 1; identity {'f1' * 8}"
          for root in range(1, 5)),
        "fleet: cycles-errors: 4 runs of 16 rounds under device-error windows passed and replayed; error windows 4; "
        "failed commands 4",
    ],
    "fleet-cycles-reconcilers": [
        *(f"fleet: cycles-reconcilers root {root}: credit pass; reconcilers ticked 4; reconciler faults 1 reached 1; "
          f"identity {'f1' * 8}" for root in range(1, 3)),
        "fleet: cycles-reconcilers: 2 runs of 16 rounds on two reconcilers a zone passed and replayed; reconciler "
        "faults 2, each reaching its named reconciler",
    ],
    "fleet-scheduled-roots": [
        *(f"fleet: scheduled volume {check}: pass"
          for check in ("no-fault root 2", "impaired root 2", "impaired-brief root 2", "stall root 2", "shared-stall root 2",
                        "control enroll-back root 2",
                        "lost-alone root 2", "correlated root 2", "correlated-late root 2", "control loss-evidence root 2",
                        "correlated-replay root 1", "held-race-rerun-first root 1")),
        *(f"fleet: scheduled volume replace-{boundary}-{ending} root 1: pass"
          for boundary in ("replacement", "createopen", "createissued", "createcreated", "recordattach", "addspare", "flip")
          for ending in ("acknowledged", "committed", "lost")),
        "fleet: scheduled volume: 12 checks and 21 crash cells passed",
        *(f"fleet: scheduled zone {check}: pass" for check in ("loss root 2", "loss-replay root 1", "settle root 2",
                                                               "foreign-pre-read root 1", "early-admission root 1", "wave root 2",
                                                               "wave-wide root 1", "control request-removed root 1",
                                                               "wave-unenrolled root 1", "wave-unenrolled root 2",
                                                               "wave-refused root 1", "wave-refused root 2",
                                                               "wave-apart root 1", "wave-apart root 2",
                                                               "wave-retried root 1", "wave-retried root 2",
                                                               "control wave-order root 1",
                                                               "planned-handoff root 2",
                                                               "control planned-handoff-request-removed root 1",
                                                               "planned-handoff-ended root 2")),
        *(f"fleet: scheduled zone handoff-{cell} root 1: pass"
          for cell in ("refused", "deadline", "unpublished", "standby-changed", "store-down", "transfer-refused", "transfer-lost", "transfer-unknown", "target-dies", "crash-after-fills-stop", "crash-after-publish", "crash-after-certify", "crash-after-withdrawal", "crash-after-transfer-request", "unread-takeover")),
        *(f"fleet: scheduled zone control handoff-{cell}-unarmed root 1: pass"
          for cell in ("refused", "deadline", "transfer-refused", "crash-after-publish", "target-dies", "unread-takeover")),
        "fleet: scheduled zone: 41 checks passed",
        *(f"fleet: scheduled repair-and-host {check} root 2: pass"
          for check in ("settle", "reenroll", "standby-loss", "double-loss", "partition-repair", "census-full", "attach-cap", "foreign",
                        "racing", "partition-loss", "false-suspicion", "deposed-owner", "dense",
                        "census-and-settle-controls")),
        *(f"fleet: scheduled repair-and-host {check} root 2: pass"
          for check in ("unknown-confirm-committed", "unknown-confirm-lost", "unknown-reserve-committed", "unknown-reserve-lost",
                        "unknown-page-committed", "unknown-page-lost", "regressed-reads")),
        *(f"fleet: scheduled repair-and-host {check}: pass"
          for check in ("census-and-settle-controls root 1", "census-and-settle-siblings root 1",
                        "census-and-settle-siblings root 2", "standby-need-dropped root 1",
                        "standby-need-dropped root 2", "retired-park-unpublished root 1", "pinned root 2", "unknown-confirm-committed root 1",
                        "unknown-reserve-committed root 1", "unknown-reserve-lost root 1", "unknown-page-lost root 1",
                        "plane-outage root 2", "store-outage root 2", "store-latency root 2",
                        "plane-call-control root 1", "stuck-enroll-detach root 1", "serving-outage root 2",
                        "serving-latency root 2", "serving-unknown root 2", "serving-hit-read-controls root 1", "serving-plant-index root 1",
                        "restart-outage root 2", "restart-latency root 2", "restart-unknown-committed root 2", "restart-unknown-lost root 1", "restart-unknown-lost root 2", "restart-kill root 2", "store-outage-unhealed root 1", "plane-outage-unhealed root 1", "restart-controls root 1",
                        "takeover-outage root 2", "takeover-latency root 2", "takeover-cas-unknown-committed root 2", "takeover-cas-unknown-lost root 1", "takeover-cas-unknown-lost root 2",
                        "restart-planted-controls root 1", "takeover-planted-controls root 1",
                        "takeover-unknown-committed root 1", "handoff root 2", "handoff-ended root 2",
                        "handoff-target-unwaited root 1", "handoff-unscaled-grace root 1",
                        "handoff-parked-withdraws root 1", "untouched-controls root 1", "whole-share root 1",
                        "host-loss-retention-controls root 1", "host-share-controls root 1",
                        "emit-once-sibling root 1", "role-read-sibling root 1", "held-status root 1",
                        "held-unrefused-control root 1",
                        "actor-replay-siblings root 1", "declared-two-held root 1", "declared-two-held-control root 1",
                        "declared-three root 1", "declared-three-control root 1",
                        "isolated-old-owner root 2", "old-host-returns root 2", "successor-stopped-before-preempt root 2", "successor-stopped-after-preempt root 2", "third-host-recovery root 2", "deposed-stale-view root 1", "deposed-stale-view root 2", "deposed-fence-control root 1", "successive-controls root 1",
                        "rerun-and-retake-controls root 1",
                        "restart-record-read-fails root 1", "restart-record-read-fails root 2", "record-read-control root 1")),
        *(f"fleet: scheduled repair-and-host {kind}-{call}-{ending} root 1: pass"
          for kind in ("enroll", "fresh")
          for index, call in enumerate(("reserve", "record", "attach", "enroll", "designate"))
          for at, ending in enumerate(("acknowledged", "committed", "lost"))
          if not (at == index % 3 and (kind == "fresh") == (index % 2 == 1))),
        "fleet: scheduled repair-and-host: 90 checks and 25 crash cells passed",
        *(f"fleet: scheduled roots-and-replays {check}: pass"
          for check in ("restarts-six root 2", "restarts-six root 3", "host-loss root 2", "host-loss-replay root 3",
                        "repair-replay root 1", "impaired-replay root 1", "hostile-profiles root 1")),
        "fleet: scheduled roots-and-replays: 7 checks passed",
        *(f"fleet: scheduled zone-rule {check} root 1: pass"
          for check in ("paused", "control role-end", "control pair-drop", "control detach", "control listing-withheld",
                        "control detach-withheld")),
        "fleet: scheduled unknown-bump standby-takeover root 6: pass",
        "fleet: scheduled sweeps credit-and-refusals root 1: pass",
        "fleet: scheduled cycles control errors-withheld root 1: pass",
        *(f"fleet: scheduled alarms-{scenario} root 1: pass"
          for scenario in ("host-loss", "partition-loss", "partition-loss-at", "false-suspicion", "owner-pause", "owner-isolation", "page-regressed", "record-regressed", "record-namespace", "settle", "forged", "reconciler-namespace", "reconciler-regressed", "tiny-settle", "az-settle", "reenroll", "standby-loss", "standby-silent", "double-loss", "quorum-loss", "unknown-bump", "partition-repair", "partition-repair-at", "census-full", "past-target", "attach-survivor", "attach-closed", "foreign", "foreign-attach", "racing", "slot-moved", "handoff", "handoff-ended", "zone-loss", "zone-impaired", "zone-deposed",
                           "impaired", "impaired-brief", "stall", "lost-alone", "correlated", "correlated-late",
                           "shared-stall", "wave", "wave-wide", "wave-apart", "wave-unenrolled", "wave-refused", "wave-retried",
                           "planned-handoff", "planned-handoff-ended")),
        *(f"fleet: scheduled alarms-handoff-{cell} root 1: pass"
          for cell in ("refused", "deadline", "unpublished", "standby-changed", "store-down", "transfer-refused", "transfer-lost", "transfer-unknown", "target-dies", "crash-after-fills-stop", "crash-after-publish", "crash-after-certify", "crash-after-withdrawal", "crash-after-transfer-request", "unread-takeover")),
        *(f"fleet: scheduled alarms-unknown-{write}-{ending} root 1: pass"
          for write in ("confirm", "reserve", "page") for ending in ("committed", "lost")),
        *(f"fleet: scheduled alarms-{kind}-{call}-{ending} root 1: pass"
          for kind in ("enroll", "fresh")
          for call in ("reserve", "record", "attach", "enroll", "designate")
          for ending in ("acknowledged", "committed", "lost")),
        *(f"fleet: scheduled alarms-replace-{boundary}-{ending} root 1: pass"
          for boundary in ("replacement", "createopen", "createissued", "createcreated", "recordattach", "addspare", "flip")
          for ending in ("acknowledged", "committed", "lost")),
        *(f"fleet: scheduled alarms-control-{control}-row root 1: pass" for control in ("missing", "extra", "past-target", "quorum-unreachable")),
        "fleet: scheduled alarms: 123 sets passed, 1 not run, 24 not judged, 4 controls failed by the rule",
    ],
    "slot-reuse-cycles": [
        *(f"cycles: seed {seed} cycles 24: safety pass; containment pass; retention pass; progress pass; quiescent conservation pass; "
          f"publish-aligned conservation inconclusive [no checkpoint or frontier publication follows a quiescent boundary]; "
          f"plateau inconclusive [no accepted plateau band]; identity {identity}"
          for seed, identity in enumerate(SLOT_REUSE_IDENTITIES, start=1)),
        "cycles: slot-reuse: 16 seeds of 24 cycles; replacements 384 drops 384 preempts 9 live-max 3; every run passed its "
        "four verdicts and its quiescent conservation, and no replaced host returned",
    ],
    "deeper-suffix-trees": [
        "deeper-suffix: depth=4 children=3 faults=12 advances=16: 57 nodes credited, 36 leaves walked alike, 77 unexplored, "
        "deepest leaf 4, 0 problems",
        "deeper-suffix: depth=7 children=2 faults=12 advances=16: 254 nodes credited, 128 leaves walked alike, 281 unexplored, "
        "deepest leaf 7, 0 problems",
        "deeper-suffix: 2 trees complete within their bounds, every leaf passing",
    ],
    # The witness lines the architecture qualification tests print on a host with every feature of their kernels.
    "x86-crc-chains": ["isa: crc-chains ran 1905 times; x86_64 sse4.2=true pclmulqdq=true"],
    "x86-crc-narrow": ["isa: crc-narrow ran 2000 times; x86_64 sse4.2=true pclmulqdq=true"],
    "x86-crc-wide": ["isa: crc-wide ran 1408 times; x86_64 sse4.2=true pclmulqdq=true avx512f=true vpclmulqdq=true"],
    **{f"x86-hmac-{count}": [f"isa: hmac-wide-{count} ran 2 times; {X86_HMAC}"] for count in (9, 15, 16, 17)},
    "x86-index-full-groups": ["isa: index-vector ran 1 times; x86_64 avx512f=true vpclmulqdq=true"],
    "aarch64-sha2-chains": [f"isa: sha2-{chains} ran 2278 times; aarch64 sha2=true" for chains in ("two", "three", "four")],
    "aarch64-sha2-one": ["isa: sha2-one ran 1694 times; aarch64 sha2=true sha3=true"],
    "aarch64-sha2-one-request": ["isa: sha2-one-request ran 1536 times; aarch64 sha2=true sha3=true"],
    "aarch64-sha2-lone": ["isa: sha2-lone ran 82 times; aarch64 sha2=true sha3=true", "isa: hmac-lone ran 8 times; aarch64 sha2=true sha3=true", "isa: group-lone ran 4 times; aarch64 sha2=true sha3=true"],
    "aarch64-crc-lanes": ["isa: crc-lanes ran 1905 times; aarch64 crc=true aes=true"],
    "aarch64-crc-instruction": ["isa: crc-instruction ran 15665 times; aarch64 crc=true"],
    "aarch64-crc-pmull": ["isa: crc-pmull ran 2816 times; aarch64 crc=true aes=true"],
    "aarch64-polyval-pmull": ["isa: polyval-pmull ran 28806 times; aarch64 neon=true aes=true sha3=true"],
    "aarch64-hmac-quad": ["isa: hmac-quad-16 ran 528 times; aarch64 sha2=true"],
    "aarch64-sha2-tail": ["isa: sha2-tail ran 12 times; aarch64 sha2=true", "isa: hmac-tail ran 12 times; aarch64 sha2=true"],
    "aarch64-entropy-svc": ["isa: entropy-svc ran 8 times; aarch64 svc=true"],
}
PUT_SOURCES = {"net::put_tests::": "net/put_tests.rs", "net::upload_tests::": "net/upload_tests.rs"}
def put_census_problems(registry, sources):
    """Compare the PUT and upload ignores the registry and the source modules record.

    The two must name the same tests, and each registered row is
    `flaky-quarantine`, the class the nightly job repeats.
    """
    put_modules = tuple(sources)
    rows = sorted((row for row in registry["rows"] if row["cfg"] == "ordinary" and row["id"].startswith(put_modules)), key=lambda row: row["id"])
    registered = [row["id"] for row in rows]
    problems, source = [], []
    for module, text in sources.items():
        found = IGNORE_ATTRIBUTE.findall(text)
        if text.count("#[ignore") != len(found):
            problems.append(f"{module} carries an ignore attribute without cause text on a test fn")
        source += [module + name for _, name in found]
    if registered != sorted(source):
        problems.append(f"the registry {registered} and the source {sorted(source)} disagree")
    problems += [
        f"{row['id']} is {row['class']}; an ignored PUT or upload test is flaky-quarantine so the nightly job repeats it"
        for row in rows if row["class"] != "flaky-quarantine"
    ]
    return problems


# The architectures of the hosts that run the workspace lane.
LANE_ARCHES = ("x86_64", "aarch64")
# The cfg options the workspace lane's test build sets or leaves unset on a 64-bit Linux host of either
# architecture, and the values of its key-value options but `target_arch`: the dev profile with its debug
# assertions, under no model checker or interpreter.
LANE_OPTIONS = {"test": True, "debug_assertions": True, "miri": False, "loom": False}
LANE_VALUES = {"target_os": {"linux"}, "target_pointer_width": {"64"}, "target_has_atomic": {"8", "16", "32", "64", "ptr"}}
# The values one architecture's build holds beside those: aarch64 has 128-bit atomics.
LANE_ARCH_VALUES = {"aarch64": {"target_has_atomic": {"128"}}}
CFG_ATTRIBUTE = re.compile(r"#!?\[\s*cfg\s*\(")
INNER_ATTRIBUTE = re.compile(r"^[ \t]*(" + RECEIPTS.ATTRIBUTE.replace("#", "#!", 1) + ")", re.M)


def lane_values(name, arch):
    """The values the workspace lane's test build on a host of `arch` holds for the key-value option `name`."""
    return LANE_VALUES[name] | LANE_ARCH_VALUES.get(arch, {}).get(name, set())


def cfg_holds(predicate, arch):
    """Whether the cfg predicate `predicate` holds in the workspace lane's test build on a host of `arch`: `all`,
    `any` and `not` over the options of `LANE_OPTIONS`, the key-value options of `LANE_VALUES` and `target_arch`.
    A predicate that names another option, or that does not parse, raises ValueError."""
    tokens = re.findall(r'\w+|"[^"]*"|[(),=]|\S', predicate)

    def parse(at):
        name = tokens[at]
        if name in ("all", "any", "not") and tokens[at + 1] == "(":
            values, at = [], at + 2
            while tokens[at] != ")":
                value, at = parse(at)
                values.append(value)
                if tokens[at] not in (",", ")"):
                    raise ValueError(f"cfg({predicate}) does not parse")
                at += tokens[at] == ","
            if name == "not" and len(values) != 1:
                raise ValueError(f"not() takes one predicate in cfg({predicate})")
            return (not values[0] if name == "not" else all(values) if name == "all" else any(values)), at + 1
        if tokens[at + 1:at + 2] == ["="]:
            value = tokens[at + 2]
            if not value.startswith('"'):
                raise ValueError(f"cfg({predicate}) does not parse")
            if name != "target_arch" and name not in LANE_VALUES:
                raise ValueError(f"cfg({predicate}) names {name}, which the workspace lane's build declares no value for")
            return (value[1:-1] == arch if name == "target_arch" else value[1:-1] in lane_values(name, arch)), at + 3
        if name not in LANE_OPTIONS:
            raise ValueError(f"cfg({predicate}) names {name}, which the workspace lane's build declares no value for")
        return LANE_OPTIONS[name], at + 1

    try:
        value, at = parse(0)
    except IndexError:
        raise ValueError(f"cfg({predicate}) does not parse") from None
    if at != len(tokens):
        raise ValueError(f"cfg({predicate}) does not parse")
    return value


def attributes_hold(attributes, arch):
    """Whether every `cfg` attribute of the attribute text `attributes` holds on a host of `arch`, as `cfg_holds`
    reads each. Another attribute that names `target_arch` or holds a `cfg(...)`, as a `cfg_attr` that applies one
    does, raises ValueError: this reader does not evaluate it."""
    held, rest, at = True, "", 0
    for opened in CFG_ATTRIBUTE.finditer(attributes):
        depth, end = 1, opened.end()
        while depth and end < len(attributes):
            depth += {"(": 1, ")": -1}.get(attributes[end], 0)
            end += 1
        held = cfg_holds(attributes[opened.end():end - 1], arch) and held
        rest, at = rest + attributes[at:opened.start()], end
    rest += attributes[at:]
    if "target_arch" in rest:
        raise ValueError(f"an attribute that is no cfg names target_arch: {' '.join(attributes.split())}")
    if re.search(r"\bcfg\s*\(", rest):
        raise ValueError(f"an attribute that is no cfg applies one: {' '.join(attributes.split())}")
    return held


def outside_blocks(masked, at):
    """Whether the offset `at` of a scope's masked code stands outside every brace block of the scope."""
    return masked.count("{", 0, at) == masked.count("}", 0, at)


@functools.lru_cache(maxsize=None)
def scope_views(root, directory, names):
    """Return the code and the masked code, as `rust_views` gives them, of the one module scope the module path
    `names` leads to from the crate root text `root`, whose modules resolve under `directory`, and the text of each
    inner attribute the scope holds outside every brace block: one inside an inline `mod` block or a fn body is
    that item's. A path that leads to no scope, or to scopes of differing text, raises LookupError."""
    scopes = {scope for scope, left in RECEIPTS.module_texts(root, directory, names) if not left}
    if len(scopes) != 1:
        raise LookupError(f"the module path {'::'.join(names)!r} resolves to {len(scopes)} module scopes")
    code, masked, _ = RECEIPTS.rust_views(scopes.pop(), "::".join(names))
    inner = tuple(code[found.start(1):found.end(1)] for found in INNER_ATTRIBUTE.finditer(masked)
                  if outside_blocks(masked, found.start()))
    return code, masked, inner


def lane_compiles(root, directory, test, arch, module=False):
    """Whether the workspace lane's test build on a host of `arch` compiles the fn that the test ID `test` names
    from the crate root text `root`, whose modules resolve under `directory`, or with `module` the module the path
    names: every `cfg` on the way holds there. The way is the inner attributes of each scope from the root to the
    last module, and the outer attributes of one declaration of each `mod` item and of the fn: a name declared
    twice counts where either declaration's attributes hold. A declaration stands outside every brace block of
    its scope, so a method of the fn's name is none. A name the scope before it does not declare directly raises
    LookupError."""
    names = test.split("::")
    for depth in range(len(names) + module):
        code, masked, inner = scope_views(root, directory, tuple(names[:depth]))
        if not all([attributes_hold(attributes, arch) for attributes in inner]):
            return False
        if depth == len(names):
            break
        kind = "mod" if module or depth < len(names) - 1 else "fn"
        declared = [code[found.start(1):found.end(1)]
                    for found in RECEIPTS.direct_matches(masked, (0, len(masked)), kind, names[depth])
                    if outside_blocks(masked, found.start())]
        if not declared:
            raise LookupError(f"{'::'.join(names[:depth]) or 'the crate root'} declares no {kind} {names[depth]} for {test}")
        if not any([attributes_hold(attributes, arch) for attributes in declared]):
            return False
    return True


def tree_targets(crate):
    """The `[[test]]` targets of `crate`'s manifest whose root is a file of the library's sources, `src/NAME.rs`:
    such a target compiles the library's module tree under its own root, as Kestrike's `net_unit` and
    `failover_unit` do."""
    manifest = (ROOT / "crates" / crate / "Cargo.toml").read_text(encoding="utf-8")
    return set(re.findall(r'(?m)^name = "(\w+)"\npath = "src/\w+\.rs"$', manifest))


def libtest_roots():
    """Yield `(crate, target, root text, module directory)` for each ordinary target that requires witnesses and
    runs libtest: the crate's library, read as `crate_roots` reads it, a target of `tree_targets`, whose modules
    are the library's, read the same way, or the integration test `tests/TARGET.rs`.
    A custom-harness target names its cases in a table of its own, which `lane_compiles` does not read."""
    for crate, declared in INVENTORY["ordinary"].items():
        custom = select_tests.custom_harnesses(crate)
        for target in declared.get("required", {}):
            source = ROOT / "crates" / crate
            if target in custom:
                continue
            if target == crate.replace("-", "_") or target in tree_targets(crate):
                yield (crate, target, *RECEIPTS.crate_roots(source / "src")[0])
            else:
                yield crate, target, (source / "tests" / f"{target}.rs").read_text(encoding="utf-8"), source / "tests"


TEST_ATTRIBUTE = re.compile(r"^[ \t]*#\[test\]", re.M)


def lane_witness(root, directory, module, arch):
    """Return the ID of one test that the workspace lane's test build on a host of `arch` compiles at or below the
    module `module`, from the crate root text `root` whose modules resolve under `directory`, or None where the
    reader finds none. The tests read are the `#[test]` fns that the module's scope and then the scopes of the
    modules below it declare directly, outside every brace block and under no `#[cfg(any())]`, and the one
    returned is the first that `lane_compiles` holds. A scope `scope_views` cannot read and a test whose `cfg`
    `lane_compiles` cannot read are passed over, and a test a macro declares, as `include!` does, is not read:
    None says that the reader found no test, not that the build compiles none."""
    pending = [tuple(module.split("::"))]
    for path in pending:
        try:
            code, masked, _ = scope_views(root, directory, path)
        except LookupError:
            continue
        for (kind, name), matches in RECEIPTS.item_index(masked).items():
            direct = [code[found.start(1):found.end(1)] for found in matches
                      if outside_blocks(masked, found.start()) and not RECEIPTS.UNBUILT.search(found[1])]
            test = "::".join((*path, name))
            if kind == "mod":
                pending.append((*path, name))
            elif any(TEST_ATTRIBUTE.search(attributes) for attributes in direct):
                try:
                    if lane_compiles(root, directory, test, arch):
                        return test
                except ValueError:
                    continue
    return None


def lane_listing(crate, target, root, directory, arch, required=None):
    """Return the runnable names the workspace lane lists for `target` on a host of `arch`, as far as its witnesses
    `required` go, the target's own unless given: each required control that host's build compiles, and the test
    `lane_witness` finds under each required module, or no name where it finds none. A module the witnesses
    declare unbuilt for `arch` adds no name where a `cfg` on the way to it keeps it from that build, which holds
    for every test under it. Where the build compiles the module, the listing holds the test `lane_witness` finds
    under it, and where it finds none this raises ValueError, since the reader cannot tell a module with no
    compiled test from one whose tests a macro declares. Each name stands once."""
    required = INVENTORY["ordinary"][crate]["required"][target] if required is None else required
    names = [name for name in required["tests"] if lane_compiles(root, directory, name, arch)]
    names += [lane_witness(root, directory, module, arch) for module in required["modules"]]
    for module in required.get("unbuilt", {}).get(arch, []):
        if lane_compiles(root, directory, module, arch, module=True):
            names.append(lane_witness(root, directory, module, arch))
            if names[-1] is None:
                raise ValueError(f"the build for {arch} compiles the module {module}, declared unbuilt for it, and "
                                 "the reader finds no test under it: gate the module, since a test a macro declares is not read")
    return [name for name in dict.fromkeys(names) if name is not None]


def lane_ignores(crate, target, root, directory, arch, ignored=None):
    """Return the ignored names the workspace lane lists for `target` on a host of `arch`: each test of `ignored`,
    the ones the registry ignores for the target unless given, that the host's build compiles."""
    ignored = INVENTORY["ordinary"][crate]["ignored"].get(target, []) if ignored is None else ignored
    return [name for name in ignored if lane_compiles(root, directory, name, arch)]


def listing(names, header=None):
    lines = [header] if header else []
    lines += [f"{name}: test" for name in names]
    lines += ["", f"{len(names)} test{'s' if len(names) != 1 else ''}, 0 benchmarks"]
    return "\n".join(lines) + "\n"


def outcomes(ran, ignored=(), failed=()):
    lines = [f"test {name} ... {'FAILED' if name in failed else 'ok'}" for name in ran]
    lines += [f"test {name} ... ignored, needs the fence" for name in ignored]
    return "\n".join(lines) + "\n"


def row_owner(lane, line):
    """The row of qualified lane `lane` that prints `line`: the row whose sample lines hold it, else the first row
    whose bound, witness or member pattern it matches, else None."""
    rows = INVENTORY["qualified"][lane]["rows"]
    exact = [row for row in rows if line in ROW_LINES.get(row["id"], [])]
    if exact:
        return exact[0]
    return next((row for row in rows if any(re.search(pattern, line) for pattern in row_patterns(row))), None)


def row_patterns(row):
    """The bound, witness and member patterns a qualified row's lines must match."""
    return [*([row["bound"]] if "bound" in row else []), *row.get("witnesses", []), *([row["member"]] if "member" in row else [])]


def placed_outcomes(lane, ran, lines, failed=()):
    """The outcome lines of `ran` with each of `lines` printed by a case of the row that prints it, just before
    that case's first outcome, as a run under `--nocapture` prints a case's output before its outcome, and in a lane
    of its crate's library after the case's start line, as libtest prints it on one thread; a line no row prints, or
    whose row has no case in `ran`, comes before the first outcome."""
    printed = {name: [] for name in ran}
    first = []
    for line in lines:
        row = row_owner(lane, line)
        cases = [test for test in (row or {}).get("tests", []) if test in printed]
        (printed[cases[0]] if cases else first).append(line)
    body = "".join(f"{line}\n" for line in first)
    started = select_tests.libtest_lane(INVENTORY["qualified"][lane])
    for name in ran:
        verdict, own = "FAILED" if name in failed else "ok", printed.pop(name, [])
        if started and own:
            body += f"test {name} ... {own[0]}\n" + "".join(f"{line}\n" for line in own[1:]) + f"{verdict}\n"
        else:
            body += "".join(f"{line}\n" for line in own) + f"test {name} ... {verdict}\n"
    return body


def ordinary_run(runnable=ORDINARY_RUNNABLE, ignored=None, header=ORDINARY_HEADER):
    ignored = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"] if ignored is None else ignored
    return f"{header}\n{outcomes(runnable, ignored)}{summary(len(runnable), 0, len(ignored))}\n"


def loom_run(module="credit_model", header=LOOM_HEADER):
    declared = INVENTORY["loom"][module]
    ran = [name for name in declared["tests"] if name not in declared["ignored"]]
    return f"{header}\n\nrunning {len(declared['tests'])} tests\n{outcomes(ran, declared['ignored'])}\n{summary(len(ran), 0, len(declared['ignored']), 1484)}\n"


def summary(passed, failed, ignored, filtered=0):
    return (
        f"test result: {'ok' if failed == 0 else 'FAILED'}. {passed} passed; {failed} failed; "
        f"{ignored} ignored; 0 measured; {filtered} filtered out; finished in 0.79s"
    )


class SelectTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-select-")
        self.addCleanup(self.temp.cleanup)
        self.dir = Path(self.temp.name)

    def file(self, name, text):
        path = self.dir / name
        path.write_text(text)
        return str(path)

    def select(self, *args):
        result = subprocess.run(
            [sys.executable, str(SCRIPT), *args], capture_output=True, text=True, check=False,
        )
        try:
            return result.returncode, json.loads(result.stdout)
        except ValueError:
            self.fail(f"no JSON report: {result.stdout!r} {result.stderr!r}")

    def loom(self, names=None, ignored=None, output=None, exit_code=0, module="credit_model"):
        declared = INVENTORY["loom"][module]
        names = declared["tests"] if names is None else names
        ignored = declared["ignored"] if ignored is None else ignored
        args = [
            "run" if output is not None else "listing", "--cfg", "loom", "--module", module,
            "--list", self.file("list", listing(names, LOOM_HEADER)),
            "--ignored", self.file("ignored", listing(ignored, LOOM_HEADER)),
        ]
        if output is not None:
            args += ["--output", self.file("output", output), "--exit", str(exit_code)]
        return self.select(*args)

    def ordinary(self, runnable=ORDINARY_RUNNABLE, ignored=None, output=None, exit_code=0, arch=None):
        declared = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        ignored = declared if ignored is None else ignored
        args = [
            "run" if output is not None else "listing", "--cfg", "ordinary", "--crate", "kestrike",
            "--target", "kestrike", *(["--arch", arch] if arch else []),
            "--list", self.file("list", listing(runnable + ignored, ORDINARY_HEADER)),
            "--ignored", self.file("ignored", listing(ignored, ORDINARY_HEADER)),
        ]
        if output is not None:
            args += ["--output", self.file("output", output), "--exit", str(exit_code)]
        return self.select(*args)

    def judged(self, *args, inventory=None):
        """The judge's exit code and report for `args`, run in this process, against `inventory` in the committed
        one's place when given."""
        path = select_tests.INVENTORY if inventory is None else self.file("inventory.json", json.dumps(inventory))
        with unittest.mock.patch.object(select_tests, "INVENTORY", path), \
                contextlib.redirect_stdout(io.StringIO()) as stdout, contextlib.redirect_stderr(io.StringIO()):
            code = select_tests.main(list(args))
        try:
            return code, json.loads(stdout.getvalue())
        except ValueError:
            self.fail(f"no JSON report: {stdout.getvalue()!r}")

    def test_an_aarch64_listing_omits_the_controls_of_its_unbuilt_modules_and_no_other(self):
        """`--arch aarch64` requires no control under the modules an inventory declares unbuilt there and refuses a
        listed test of them; no `--arch`, and `--arch x86_64`, require every control. The module declared here holds
        anchors that no catalog record cites; a declaration that holds every test of a record is refused for it, and
        one the sources contradict is refused by the listing they compile. The committed inventory declares no
        module unbuilt, so `--arch` requires every control of it."""
        modules = ["bind::uptime_tests"]
        declared = copy.deepcopy(COMMITTED)
        declared["ordinary"]["kestrike"]["required"]["kestrike"]["unbuilt"] = {"aarch64": modules}
        gated = sorted(name for name in REQUIRED["tests"] if name.startswith(modules[0] + "::"))
        kept = [name for name in ORDINARY_RUNNABLE if name not in gated]
        self.assertTrue(gated and set(gated) < set(ORDINARY_RUNNABLE), gated)
        ignored = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]

        def ordinary(runnable, arch, output=None):
            return self.judged(
                "run" if output else "listing", "--cfg", "ordinary", "--crate", "kestrike", "--target", "kestrike",
                *(["--arch", arch] if arch else []),
                "--list", self.file("list", listing(runnable + ignored, ORDINARY_HEADER)),
                "--ignored", self.file("ignored", listing(ignored, ORDINARY_HEADER)),
                *(["--output", self.file("output", output), "--exit", "0"] if output else []),
                inventory=declared,
            )

        code, report = ordinary(kept, "aarch64", output=ordinary_run(runnable=kept))
        self.assertEqual(code, 0, report)
        self.assertEqual(report["targets"]["kestrike"]["witnesses"]["controls"], sorted(set(REQUIRED["tests"]) - set(gated)))
        for arch in (None, "x86_64"):
            code, report = ordinary(kept, arch)
            self.assertEqual(code, 1, report)
            self.assertIn(f"omits required controls {gated}", report["reason"])
        code, report = ordinary(kept + gated[:1], "aarch64")
        self.assertEqual(code, 1, report)
        self.assertIn(f"lists tests of modules unbuilt for aarch64 {gated[:1]}", report["reason"])
        for unbuilt in ({"riscv64": modules}, {"aarch64": []}, {"aarch64": modules * 2}, [modules]):
            broken = copy.deepcopy(COMMITTED)
            broken["ordinary"]["kestrike"]["required"]["kestrike"]["unbuilt"] = unbuilt
            with self.subTest(unbuilt=unbuilt), self.assertRaisesRegex(select_tests.Refusal, "malformed inventory"):
                select_tests.load_inventory(self.file("inventory.json", json.dumps(broken)))
        bare = copy.deepcopy(COMMITTED)
        bare["ordinary"]["kestrike"]["required"]["kestrike"]["unbuilt"] = {"aarch64": ["entropy::syscall_tests"]}
        catalog = copy.deepcopy(CATALOG)
        catalog["records"] += [
            {"id": "another-job", "job": "loom", "tests": ["entropy::syscall_tests::a_test"], "controls": []},
            {"id": "cites-nothing", "job": "workspace", "tests": [], "controls": []},
            "no record",
        ]
        registry = select_tests.load_registry(select_tests.REGISTRY, COMMITTED["baseline"])
        with self.assertRaises(select_tests.Refusal) as refused:
            select_tests.declare(bare, registry, catalog)
        self.assertEqual(refused.exception.code, 1)
        self.assertEqual(str(refused.exception), (
            "crate kestrike declares unbuilt for aarch64 every runnable test of the catalog workspace records "
            "['boot-nonce-requires-complete-entropy', 'entropy-progress-after-finite-interruptions'] in kestrike"))
        root, directory = RECEIPTS.crate_roots(ROOT / "crates/kestrike/src")[0]
        compiled = lane_listing("kestrike", "kestrike", root, directory, "aarch64")
        code, report = self.lane_judgment("kestrike", "kestrike", compiled, ignored, "aarch64", inventory=declared)
        self.assertEqual(code, 1, report)
        self.assertIn(f"lists tests of modules unbuilt for aarch64 {gated}", report["reason"])
        code, report = self.ordinary(runnable=kept + gated, arch="aarch64")
        self.assertEqual(code, 0, report)
        code, report = self.ordinary(runnable=kept, arch="aarch64")
        self.assertEqual(code, 1, report)
        self.assertIn(f"omits required controls {gated}", report["reason"])
        result = subprocess.run([sys.executable, str(SCRIPT), "listing", "--cfg", "ordinary", "--arch", "riscv64",
                                 "--list", self.file("l", ""), "--ignored", self.file("i", "")],
                                capture_output=True, text=True, check=False)
        self.assertEqual((result.returncode, result.stdout), (2, ""))
        self.assertIn("argument --arch: invalid choice: 'riscv64'", result.stderr)

    def test_a_declaration_is_refused_for_a_record_no_runnable_test_would_hold(self):
        """A record of the target's catalog job is held on an architecture by a cited test that a listing of that
        architecture must hold as runnable. A cited test under the target's unbuilt modules is none, nor is one the
        registry ignores for the target, nor one another target requires and declares unbuilt there, whether or not
        the target of the catalog job declares a module itself."""
        module, ignore = "bind::uptime_tests", ORDINARY_IGNORED[0]
        worker = WORKER_REQUIRED["tests"][0]
        cited = f"{module}::a_cited_test"
        self.assertFalse(ignore.startswith(module + "::") or worker.startswith(module + "::"))
        catalog = copy.deepcopy(CATALOG)
        catalog["records"] += [
            {"id": "cites-an-ignore", "job": "workspace", "tests": [cited, ignore], "controls": []},
            {"id": "cites-outside", "job": "workspace", "tests": [cited, "bind::beside_tests::a_cited_test"], "controls": []},
            {"id": "cites-another-target", "job": "workspace", "tests": [cited, worker], "controls": []},
            {"id": "cites-only-another-target", "job": "workspace", "tests": [worker], "controls": []},
        ]
        registry = select_tests.load_registry(select_tests.REGISTRY, COMMITTED["baseline"])

        def refusal(**unbuilt):
            declared = copy.deepcopy(COMMITTED)
            for target, modules in unbuilt.items():
                declared["ordinary"]["kestrike"]["required"][target]["unbuilt"] = {"aarch64": modules}
            with self.assertRaises(select_tests.Refusal) as refused:
                select_tests.declare(declared, registry, catalog)
            return str(refused.exception)

        reason = "crate kestrike declares unbuilt for aarch64 every runnable test of the catalog workspace records {} in kestrike"
        self.assertEqual(refusal(kestrike=[module]), reason.format(["cites-an-ignore"]))
        self.assertEqual(refusal(sim_worker=[worker.rsplit("::", 1)[0]]), reason.format(["cites-only-another-target"]))
        self.assertEqual(refusal(kestrike=[module], sim_worker=[worker.rsplit("::", 1)[0]]),
                         reason.format(["cites-an-ignore", "cites-another-target", "cites-only-another-target"]))
        catalog["records"] = [record for record in catalog["records"]
                              if not isinstance(record, dict) or record["id"] != "cites-an-ignore"]
        declared = copy.deepcopy(COMMITTED)
        declared["ordinary"]["kestrike"]["required"]["kestrike"]["unbuilt"] = {"aarch64": [module]}
        select_tests.declare(declared, registry, catalog)

    def test_an_aarch64_listing_owes_no_runnable_test_of_a_required_module_it_does_not_build(self):
        """A module under `modules` that the inventory also declares unbuilt for aarch64, or that lies below such a
        module, holds no test in an aarch64 build: `--arch aarch64` requires no runnable test of it. No `--arch`,
        and `--arch x86_64`, require one, and a module whose name only begins with an unbuilt module's stays required.
        The committed inventory declares no module unbuilt, so the entry judged here declares one of its own."""
        unbuilt = "bind::uptime_tests"
        self.assertNotIn("unbuilt", REQUIRED)
        self.assertNotIn(unbuilt, REQUIRED["modules"])
        kept = [name for name in ORDINARY_RUNNABLE if not name.startswith(unbuilt + "::")]
        declared = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        names = select_tests.parse_listing(listing(kept + declared, ORDINARY_HEADER), "--list")
        ignored = select_tests.parse_listing(listing(declared, ORDINARY_HEADER), "--ignored")

        def judged(arch, *modules):
            required = dict(REQUIRED, unbuilt={"aarch64": [unbuilt]}, modules=REQUIRED["modules"] + list(modules))
            entry = {"required": {"kestrike": required}, "ignored": {}}
            report, _ = select_tests.judge_ordinary(INVENTORY, ["kestrike"], ["kestrike"], names, ignored, entry, arch)
            return sorted(report["kestrike"]["witnesses"]["runnable_modules"])

        self.assertEqual(judged("aarch64", unbuilt, unbuilt + "::inner"), sorted(REQUIRED["modules"]))
        for arch in (None, "x86_64"):
            with self.subTest(arch=arch), self.assertRaises(select_tests.Refusal) as refused:
                judged(arch, unbuilt)
            self.assertIn(f"lists no runnable test of required modules {[unbuilt]}", str(refused.exception))
        with self.assertRaises(select_tests.Refusal) as refused:
            judged("aarch64", unbuilt, unbuilt + "_beside")
        self.assertIn(f"lists no runnable test of required modules {[unbuilt + '_beside']}", str(refused.exception))

    def test_an_aarch64_listing_owes_no_ignore_of_a_module_it_does_not_build(self):
        """A test the registry ignores under a module an inventory declares unbuilt for aarch64 is in no aarch64
        listing: `--arch aarch64` owes no ignore of that module, in the listing and in the run, and refuses a
        listing that holds one as a test of an unbuilt module. No `--arch`, and `--arch x86_64`, owe every ignore.
        The sources compile the module declared here on aarch64, so the listing they compile is refused under it."""
        module = "storage::device::arena_tests"
        declared = copy.deepcopy(COMMITTED)
        declared["ordinary"]["kestrike"]["required"]["kestrike"]["unbuilt"] = {"aarch64": [module]}
        ignores = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        gated = sorted(name for name in ignores if name.startswith(module + "::"))
        kept = [name for name in ignores if name not in gated]
        self.assertTrue(gated and kept and not any(name.startswith(module + "::") for name in ORDINARY_RUNNABLE), gated)

        def ordinary(ignored, arch, output=None):
            return self.judged(
                "run" if output else "listing", "--cfg", "ordinary", "--crate", "kestrike", "--target", "kestrike",
                *(["--arch", arch] if arch else []),
                "--list", self.file("list", listing(ORDINARY_RUNNABLE + ignored, ORDINARY_HEADER)),
                "--ignored", self.file("ignored", listing(ignored, ORDINARY_HEADER)),
                *(["--output", self.file("output", output), "--exit", "0"] if output else []),
                inventory=declared,
            )

        code, report = ordinary(kept, "aarch64", output=ordinary_run(ignored=kept))
        self.assertEqual(code, 0, report)
        self.assertEqual(report["targets"]["kestrike"]["declared_ignored"], len(kept))
        for arch in (None, "x86_64"):
            code, report = ordinary(kept, arch)
            self.assertEqual(code, 1, report)
            self.assertIn(f"declares ignores absent from the --ignored listing {gated}", report["reason"])
            code, report = ordinary(ignores, arch, output=ordinary_run())
            self.assertEqual(code, 0, report)
        code, report = ordinary(kept + gated[:1], "aarch64")
        self.assertEqual(code, 1, report)
        self.assertIn(f"lists tests of modules unbuilt for aarch64 {gated[:1]}", report["reason"])
        root, directory = RECEIPTS.crate_roots(ROOT / "crates/kestrike/src")[0]
        compiled = lane_listing("kestrike", "kestrike", root, directory, "aarch64")
        listed = lane_ignores("kestrike", "kestrike", root, directory, "aarch64")
        self.assertEqual(listed, ignores)
        code, report = self.lane_judgment("kestrike", "kestrike", compiled, listed, "aarch64", inventory=declared)
        self.assertEqual(code, 1, report)
        self.assertIn(f"lists tests of modules unbuilt for aarch64 {gated}", report["reason"])

    def test_accepts_the_declared_loom_module_and_its_run(self):
        code, report = self.loom(output=loom_run())
        self.assertEqual(code, 0, report)
        counts = report["targets"]["credit_model"]
        self.assertEqual((counts["listed"], counts["executed"], counts["observed_ignored"]),
                         (CREDIT_MODEL_TESTS, CREDIT_MODEL_TESTS, 0))

    def test_each_loom_module_key_filters_only_its_own_module(self):
        """A module's key is the lane's test filter, so within the crate whose library the module's entry
        declares, the one crate of the inventory that holds that target, no other module or fn name holds it."""
        def names_of(crate):
            source = ROOT / "crates" / crate / "src"
            names = set()
            for path in source.rglob("*.rs"):
                names.update(path.relative_to(source).with_suffix("").parts)
                names.update(re.findall(r"\b(?:mod|fn)\s+(\w+)", path.read_text(encoding="utf-8")))
            return names

        names = {}
        for module, declared in INVENTORY["loom"].items():
            with self.subTest(module=module):
                crates = [crate for crate, held in INVENTORY["ordinary"].items() if declared["target"] in held["targets"]]
                self.assertEqual(len(crates), 1, (declared["target"], crates))
                held = names.setdefault(crates[0], names_of(crates[0]))
                self.assertTrue(all(f"::{module}::" in f"::{name}" for name in declared["tests"]), declared["tests"])
                self.assertEqual(sorted(name for name in held if module in name), [module])
        self.assertEqual(set(names), {"kestrike", "kept-threads"})

    def test_a_loom_ignore_row_is_keyed_by_module(self):
        name = "storage::credit_model::dropping_both_fences_hides_a_credit"
        ignored = select_tests.parse_listing(listing([name], LOOM_HEADER), "--ignored")
        row = {"cfg": "loom", "target": "credit_model", "id": name, "class": "brittle-bound", "cause": "x"}
        today = date.fromisoformat("2026-10-09")
        self.assertEqual(select_tests.judge_registry({("loom", "credit_model", name): row}, ("loom",), "credit_model", ignored, today), [])
        with self.assertRaises(select_tests.Refusal):
            select_tests.judge_registry({("loom", "kestrike", name): row}, ("loom",), "credit_model", ignored, today)

    def test_accepts_the_declared_ordinary_ignores_and_their_run(self):
        code, report = self.ordinary(output=ordinary_run())
        self.assertEqual(code, 0, report)
        self.assertEqual(report["targets"]["kestrike"]["runnable"], len(ORDINARY_RUNNABLE))

    def test_the_inventory_records_its_reconciled_baseline(self):
        self.assertRegex(INVENTORY["baseline"], r"^[0-9a-f]{40}$")
        code, report = self.ordinary()
        self.assertEqual((code, report["baseline"]), (0, INVENTORY["baseline"]), report)
        witnesses = report["targets"]["kestrike"]["witnesses"]
        self.assertEqual(witnesses["controls"], sorted(REQUIRED["tests"]))
        self.assertEqual(witnesses["runnable_modules"], {
            module: sum(name.startswith(module + "::") for name in ORDINARY_RUNNABLE) for module in REQUIRED["modules"]
        })
        self.assertTrue(all(witnesses["runnable_modules"].values()), witnesses)
        self.assertNotIn("executed_modules", witnesses)

    def test_the_catalog_target_requires_every_catalog_test_once(self):
        named = {
            test for record in CATALOG["records"] if record["job"] == "workspace"
            for test in [*record["tests"], *(c["test"] for c in record["controls"])]
        }
        other_target_tests = {
            test for target, witnesses in INVENTORY["ordinary"]["kestrike"]["required"].items()
            if target != "kestrike" for test in witnesses["tests"]
        }
        self.assertEqual(set(REQUIRED["tests"]) & named, named - other_target_tests)
        explicit = COMMITTED["ordinary"]["kestrike"]["required"]["kestrike"]["tests"]
        self.assertEqual(set(explicit) & named, set())
        control = sorted(named - other_target_tests)[0]
        kept = [name for name in ORDINARY_RUNNABLE if name != control]
        code, report = self.ordinary(runnable=kept)
        self.assertEqual(code, 1, report)
        self.assertIn(f"omits required controls ['{control}']", report["reason"])
        repeated = copy.deepcopy(COMMITTED)
        repeated["ordinary"]["kestrike"]["required"]["kestrike"]["tests"].append(control)
        registry = select_tests.load_registry(select_tests.REGISTRY, COMMITTED["baseline"])
        with self.assertRaises(select_tests.Refusal) as refused:
            select_tests.declare(repeated, registry, CATALOG)
        self.assertEqual(refused.exception.code, 1)
        self.assertIn(f"repeats catalog workspace tests in kestrike: ['{control}']", str(refused.exception))

    def test_each_registry_row_binds_a_declared_target(self):
        registry = select_tests.load_registry(select_tests.REGISTRY, COMMITTED["baseline"])
        for cfg, target in (("ordinary", "nowhere"), ("loom", "kestrike"), ("miri", "kernel_tools")):
            row = {"cfg": cfg, "target": target, "id": "storage::x_tests::an_ignore", "class": "brittle-bound", "cause": "x"}
            with self.subTest(cfg=cfg), self.assertRaises(select_tests.Refusal) as refused:
                select_tests.declare(COMMITTED, {**registry, (cfg, target, row["id"]): row}, CATALOG)
            self.assertIn(f"names {cfg} target {target}, which the inventory does not declare", str(refused.exception))
        loom = {"cfg": "loom", "target": "credit_model", "id": "storage::credit_model::undeclared", "class": "brittle-bound", "cause": "x"}
        with self.assertRaises(select_tests.Refusal) as refused:
            select_tests.declare(COMMITTED, {**registry, ("loom", "credit_model", loom["id"]): loom}, CATALOG)
        self.assertIn("ignores tests it does not declare", str(refused.exception))
        ignored = {
            row["id"] for row in REGISTRY["rows"] if row["cfg"] == "ordinary" and row["target"] == "kestrike"
        }
        self.assertEqual(set(INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]), ignored)

    def test_every_required_witness_names_a_source_test(self):
        source = ROOT / "crates/kestrike/src"
        for module in REQUIRED["modules"]:
            path = source.joinpath(*module.split("::"))
            files = sorted(path.rglob("*.rs")) if path.is_dir() else [path.with_suffix(".rs")]
            self.assertTrue(any(f.is_file() and "#[test]" in f.read_text(encoding="utf-8") for f in files), module)
        for name in REQUIRED["tests"]:
            function = name.rsplit("::", 1)[-1]
            self.assertRegex(RECEIPTS.module_file(name, "kestrike")[0], rf"\bfn {function}\(", name)

    def lane_judgment(self, crate, target, names, ignored, arch, inventory=None):
        """The judge's exit code and report, under `--arch` when `arch` names one, for a listing of `target` that
        holds `names` beside the ignored tests `ignored`, against `inventory` when given."""
        source = ("unittests src/lib.rs" if target == crate.replace("-", "_")
                  else f"src/{target}.rs" if target in tree_targets(crate) else f"tests/{target}.rs")
        header = f"     Running {source} (target/debug/deps/{target}-0123abcd)"
        return self.judged(
            "listing", "--cfg", "ordinary", "--crate", crate, "--target", target, *(["--arch", arch] if arch else []),
            "--list", self.file("list", listing(names + ignored, header)),
            "--ignored", self.file("ignored", listing(ignored, header)),
            inventory=inventory,
        )

    def test_each_lane_architecture_lists_every_required_control(self):
        """The listing each architecture's build compiles, its required witnesses beside the tests the registry
        ignores, is credited under `--arch`, so a module is declared unbuilt for an architecture exactly where the
        sources keep it from that build, and that listing with one control renamed is refused for the control.
        Where the target declares no module unbuilt for the architecture, a lane, which passes no `--arch`,
        credits the listing too."""
        for arch in LANE_ARCHES:
            for crate, target, root, directory in libtest_roots():
                required = INVENTORY["ordinary"][crate]["required"][target]
                names = lane_listing(crate, target, root, directory, arch)
                ignored = lane_ignores(crate, target, root, directory, arch)
                control = next(name for name in names if name in required["tests"])
                renamed = [f"{name}_renamed" if name == control else name for name in names]
                with self.subTest(arch=arch, target=target):
                    code, report = self.lane_judgment(crate, target, names, ignored, arch)
                    self.assertEqual(code, 0, f"a listing of {arch}: {report['reason']}")
                    code, report = self.lane_judgment(crate, target, renamed, ignored, arch)
                    self.assertEqual((code, report["reason"]), (1, f"{target} omits required controls ['{control}']"))
                    if arch not in required.get("unbuilt", {}):
                        code, report = self.lane_judgment(crate, target, names, ignored, None)
                        self.assertEqual(code, 0, f"a lane's listing on {arch}: {report['reason']}")

    def test_a_cfg_on_the_way_to_a_control_keeps_it_from_the_architecture_it_excludes(self):
        (self.dir / "scripted.rs").write_text("#[test]\nfn held() {}\n")
        (self.dir / "inner.rs").write_text('#![cfg(not(target_arch = "x86_64"))]\n\n#[test]\nfn held() {}\n')
        (self.dir / "twice.rs").write_text("#[test]\nfn held() {}\n")
        root = (
            '#[cfg(all(test, target_os = "linux", any(miri, not(target_arch = "aarch64"))))]\nmod scripted;\n'
            "mod inner;\n"
            '#[cfg(all(test, target_arch = "x86_64"))]\nmod twice;\n#[cfg(all(test, target_arch = "aarch64"))]\nmod twice;\n'
            'mod ghost;\n#[path = "scripted.rs"]\nmod split;\n#[path = "inner.rs"]\nmod split;\n'
            "#[cfg(test)]\nmod tests {\n"
            '    #[cfg(target_arch = "aarch64")]\n    #[test]\n    fn gated() {}\n'
            "    #[test]\n    fn free() {}\n"
            '    #[cfg(target_arch = "aarch64")]\n    #[cfg(test)]\n    #[test]\n    fn gated_first() {}\n'
            '    mod deeper {\n        #![cfg(target_arch = "x86_64")]\n\n        #[test]\n        fn held() {}\n    }\n'
            '    #[cfg_attr(target_arch = "aarch64", ignore = "x")]\n    #[test]\n    fn ignored_on_one() {}\n'
            '    #[cfg(feature = "wide")]\n    #[test]\n    fn featured() {}\n'
            "    #[cfg_attr(test, cfg(any()))]\n    #[test]\n    fn wrapped() {}\n"
            "    #[cfg_attr(test, allow(dead_code))]\n    #[test]\n    fn allowed() {}\n"
            "}\n"
        )
        compiled = {
            "scripted::held": (True, False), "inner::held": (False, True), "twice::held": (True, True),
            "tests::gated": (False, True), "tests::free": (True, True), "tests::deeper::held": (True, False),
            "tests::gated_first": (False, True), "tests::allowed": (True, True),
        }
        for test, expected in compiled.items():
            with self.subTest(test=test):
                self.assertEqual(tuple(lane_compiles(root, self.dir, test, arch) for arch in LANE_ARCHES), expected)
        modules = {"scripted": (True, False), "inner": (False, True), "tests::deeper": (True, False), "tests": (True, True)}
        for module, expected in modules.items():
            with self.subTest(module=module):
                self.assertEqual(tuple(lane_compiles(root, self.dir, module, arch, module=True) for arch in LANE_ARCHES), expected)
        gated_root = '#![cfg(target_arch = "aarch64")]\n' + root
        self.assertEqual([lane_compiles(gated_root, self.dir, "tests::free", arch) for arch in LANE_ARCHES], [False, True])
        for test, error, text in (
            ("tests::ignored_on_one", ValueError, "an attribute that is no cfg names target_arch"),
            ("tests::featured", ValueError, "names feature, which the workspace lane's build declares no value for"),
            ("tests::wrapped", ValueError, "an attribute that is no cfg applies one"),
            ("tests::absent", LookupError, "tests declares no fn absent"),
            ("absent::held", LookupError, "the crate root declares no mod absent"),
            ("ghost::held", LookupError, "the module path 'ghost' resolves to 0 module scopes"),
            ("split::held", LookupError, "the module path 'split' resolves to 2 module scopes"),
        ):
            with self.subTest(test=test), self.assertRaisesRegex(error, re.escape(text)):
                lane_compiles(root, self.dir, test, "aarch64")

    def test_a_required_module_is_listed_by_a_test_its_sources_compile_on_the_architecture(self):
        """For a required module `lane_listing` names a test the sources declare at or below it that the
        architecture's build compiles, and no name where they hold none: a module that
        compiles while each of its tests is excluded gives the judge nothing to credit the module by. An ignored
        test is listed where the architecture's build compiles it. A module declared unbuilt for the architecture
        adds no name where a `cfg` on the way to it keeps it from the build. Where the build compiles the module
        it is listed by a test the build compiles under it, so that the judge refuses the declaration, and where
        the reader finds no such test it raises: a test a macro declares, as `include!` does, is not read."""
        (self.dir / "outer.rs").write_text(
            '#[cfg(target_arch = "x86_64")]\n#[test]\nfn only_x86() {}\n\nfn helper() {}\n'
            'mod nested {\n    #[cfg(target_arch = "aarch64")]\n    #[test]\n    fn only_aarch64() {}\n}\n'
        )
        (self.dir / "cases.rs").write_text("#[test]\nfn compiled() {}\n")
        root = (
            "mod outer;\n"
            "#[cfg(test)]\nmod hollow {\n"
            '    #[cfg(target_arch = "x86_64")]\n    #[test]\n    fn only_x86() {}\n'
            "    fn helper() {}\n"
            "}\n"
            "#[cfg(test)]\nmod mixed {\n"
            '    #[cfg(feature = "wide")]\n    #[test]\n    fn featured() {}\n'
            "    #[test]\n    fn plain() {}\n"
            "}\n"
            "mod bare {\n    fn helper() {}\n    mod deeper {\n        fn helper() {}\n    }\n}\n"
            '#[cfg(not(target_arch = "aarch64"))]\nmod gone {\n    #[test]\n    fn held() {}\n}\n'
            "mod ghost;\n"
            "mod above {\n    mod ghost;\n    mod below {\n        #[test]\n        fn held() {}\n    }\n}\n"
            "mod spare {\n    #[cfg(any())]\n    #[test]\n    fn never() {}\n    #[cfg(any())]\n    mod never {}\n"
            "    #[test]\n    fn compiled() {}\n}\n"
            "mod void {\n    #[cfg(any())]\n    mod never {\n        #[test]\n        fn held() {}\n    }\n}\n"
            'mod included {\n    include!("cases.rs");\n}\n'
        )
        witnesses = {
            "hollow": ("hollow::only_x86", None), "outer": ("outer::only_x86", "outer::nested::only_aarch64"),
            "outer::nested": (None, "outer::nested::only_aarch64"), "mixed": ("mixed::plain", "mixed::plain"),
            "bare": (None, None), "gone": ("gone::held", None), "ghost": (None, None),
            "above": ("above::below::held", "above::below::held"), "spare": ("spare::compiled", "spare::compiled"),
            "void": (None, None), "included": (None, None),
        }
        for module, expected in witnesses.items():
            with self.subTest(module=module):
                self.assertEqual(tuple(lane_witness(root, self.dir, module, arch) for arch in LANE_ARCHES), expected)
        required = {"modules": ["hollow", "mixed", "outer", "outer::nested"], "tests": ["mixed::plain"]}
        listings = [lane_listing("kestrike", "kestrike", root, self.dir, arch, required) for arch in LANE_ARCHES]
        self.assertEqual(listings, [["mixed::plain", "hollow::only_x86", "outer::only_x86"],
                                    ["mixed::plain", "outer::nested::only_aarch64"]])
        for names, module in zip(listings, ("outer::nested", "hollow")):
            with self.assertRaises(select_tests.Refusal) as refused:
                select_tests.check_witnesses("kestrike", set(names), required, {"kestrike": {}})
            self.assertEqual(str(refused.exception), f"kestrike lists no runnable test of required modules ['{module}']")
        declared = dict(required, unbuilt={"aarch64": ["gone", "spare", "above", "mixed"]})
        self.assertEqual([lane_listing("kestrike", "kestrike", root, self.dir, arch, declared) for arch in LANE_ARCHES],
                         [listings[0], listings[1] + ["spare::compiled", "above::below::held"]])
        declared = dict(declared, tests=["spare::compiled", "mixed::plain"])
        self.assertEqual(lane_listing("kestrike", "kestrike", root, self.dir, "aarch64", declared),
                         ["spare::compiled", "mixed::plain", "outer::nested::only_aarch64", "above::below::held"])
        for module, error, text in (
            ("included", ValueError, "the build for aarch64 compiles the module included, declared unbuilt for it"),
            ("void", ValueError, "the build for aarch64 compiles the module void, declared unbuilt for it"),
            ("absent", LookupError, "the crate root declares no mod absent"),
        ):
            with self.subTest(unbuilt=module), self.assertRaisesRegex(error, re.escape(text)):
                lane_listing("kestrike", "kestrike", root, self.dir, "aarch64", dict(required, unbuilt={"aarch64": [module]}))
        ignored = ["hollow::only_x86", "mixed::plain"]
        self.assertEqual([lane_ignores("kestrike", "kestrike", root, self.dir, arch, ignored) for arch in LANE_ARCHES],
                         [ignored, ignored[1:]])

    def test_an_inner_attribute_of_a_block_is_no_attribute_of_its_module(self):
        """An inner attribute inside a fn body or another brace block of a module's scope is none of the module's:
        rustc applies it to the fn. A test beside that fn compiles wherever the way to it holds. A fn of the
        test's name inside a brace block, as a method of an `impl`, is no declaration of the test."""
        (self.dir / "filed.rs").write_text(
            '#![cfg(not(target_arch = "x86_64"))]\n\nfn helper() {\n    #![cfg(target_arch = "x86_64")]\n}\n\n'
            "#[test]\nfn held() {}\n"
        )
        root = (
            "mod filed;\n"
            "#[cfg(test)]\nmod tests {\n"
            '    fn helper() {\n        #![cfg(target_arch = "aarch64")]\n    }\n'
            '    impl Shape {\n        fn method(&self) {\n            #![cfg(target_arch = "aarch64")]\n        }\n    }\n'
            "    #[test]\n    fn held() {}\n"
            '    mod inner {\n        #![cfg(target_arch = "x86_64")]\n\n        #[test]\n        fn held() {}\n    }\n'
            "}\n"
            "#[cfg(test)]\nmod shadowed {\n"
            "    struct Shape;\n    impl Shape {\n        fn held(&self) {}\n    }\n"
            '    #[cfg(target_arch = "x86_64")]\n    #[test]\n    fn held() {}\n'
            "}\n"
        )
        compiled = {"tests::held": (True, True), "tests::inner::held": (True, False), "filed::held": (False, True),
                    "shadowed::held": (True, False)}
        for test, expected in compiled.items():
            with self.subTest(test=test):
                self.assertEqual(tuple(lane_compiles(root, self.dir, test, arch) for arch in LANE_ARCHES), expected)

    def test_a_cfg_predicate_is_read_under_the_workspace_lanes_build(self):
        held = {
            "test": (True, True), "debug_assertions": (True, True), "miri": (False, False), "not(loom)": (True, True),
            'target_os = "linux"': (True, True), 'target_os = "macos"': (False, False),
            'target_pointer_width = "64"': (True, True), 'target_has_atomic = "64"': (True, True),
            'target_arch = "aarch64"': (False, True), 'not(target_arch = "aarch64")': (True, False),
            'target_has_atomic = "128"': (False, True),
            "all()": (True, True), "any()": (False, False), 'all(test, target_arch = "x86_64")': (True, False),
            'any(miri, target_arch = "x86_64")': (True, False), 'all(test, any(miri, not(target_arch = "aarch64")),)': (True, False),
        }
        for predicate, expected in held.items():
            with self.subTest(predicate=predicate):
                self.assertEqual(tuple(cfg_holds(predicate, arch) for arch in LANE_ARCHES), expected)
        for predicate in ("kani", 'feature = "wide"', "all(test", "not(test, miri)", "test miri", "all(test miri)",
                          "all(test))", "target_os = linux", "target_os =", ""):
            with self.subTest(predicate=predicate), self.assertRaises(ValueError):
                cfg_holds(predicate, "aarch64")

    def test_the_lane_values_are_the_ones_rustc_prints_for_each_architecture(self):
        """The values the reader holds for the key-value `cfg` options of each architecture's build are the ones
        `rustc --print cfg` prints for that architecture's Linux target. Skipped where no rustc is installed."""
        rustc = shutil.which("rustc")
        if rustc is None:
            self.skipTest("no rustc on PATH")
        for arch in LANE_ARCHES:
            printed = subprocess.run([rustc, "--print", "cfg", "--target", f"{arch}-unknown-linux-gnu"],
                                     capture_output=True, text=True, check=True).stdout
            values = {}
            for line in printed.splitlines():
                name, valued, value = line.partition("=")
                if valued:
                    values.setdefault(name, set()).add(value.strip('"'))
            with self.subTest(arch=arch):
                self.assertEqual(values["target_arch"], {arch})
                self.assertEqual({name: lane_values(name, arch) for name in LANE_VALUES},
                                 {name: values[name] for name in LANE_VALUES})

    def test_rejects_an_omitted_put_module_while_unrelated_tests_remain(self):
        for module in REQUIRED["modules"]:
            kept = [name for name in ORDINARY_RUNNABLE if not name.startswith(module + "::")]
            code, report = self.ordinary(runnable=kept)
            self.assertEqual(code, 1, report)
            self.assertIn(f"no runnable test of required modules ['{module}']", report["reason"])
            self.assertEqual(report["targets"]["kestrike"]["runnable"], len(kept))

    def test_rejects_an_omitted_put_control_while_unrelated_tests_remain(self):
        for control in (REQUIRED["tests"][0], REQUIRED["tests"][-1]):
            kept = [name for name in ORDINARY_RUNNABLE if name != control]
            code, report = self.ordinary(runnable=kept)
            self.assertEqual(code, 1, report)
            self.assertIn(f"omits required controls ['{control}']", report["reason"])
            ignored = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
            code, report = self.ordinary(runnable=kept, ignored=ignored + [control])
            self.assertEqual(code, 1, report)
            self.assertIn(f"ignored tests without a registry row ['kestrike: {control}']", report["reason"])

    def test_rejects_a_run_that_renames_a_required_control_or_module(self):
        ignored = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        control = REQUIRED["tests"][0]
        ran = [f"{name}_renamed" if name == control else name for name in ORDINARY_RUNNABLE]
        code, report = self.ordinary(output=ordinary_run(runnable=ran))
        self.assertEqual(code, 4, report)
        self.assertIn(f"executed tests outside the listing ['{control}_renamed']", report["reason"])
        self.assertNotIn("executed_modules", report["targets"]["kestrike"]["witnesses"],
                         "a refused run records no executed witnesses")
        module = "storage::oracle_custody_tests::"
        ran = [name.replace(module, "storage::other_tests::", 1) if name.startswith(module) else name for name in ORDINARY_RUNNABLE]
        code, report = self.ordinary(output=ordinary_run(runnable=ran))
        self.assertEqual(code, 4, report)
        self.assertIn("executed tests outside the listing ['storage::other_tests::", report["reason"])
        ran = [name for name in ORDINARY_RUNNABLE if name != control]
        code, report = self.ordinary(output=f"{ORDINARY_HEADER}\n{outcomes(ran, ignored)}{summary(len(ran), 0, 16)}\n")
        self.assertEqual(code, 4, report)
        self.assertIn(f"executed {len(ran)} of {len(ran) + 1} runnable", report["reason"])
        code, report = self.ordinary(output=ordinary_run())
        self.assertEqual(code, 0, report)
        witnesses = report["targets"]["kestrike"]["witnesses"]
        self.assertEqual(witnesses["executed_modules"], witnesses["runnable_modules"])
        self.assertEqual(witnesses["executed_modules"], {
            module: sum(name.startswith(module + "::") for name in ORDINARY_RUNNABLE) for module in REQUIRED["modules"]
        })

    def test_rejects_zero_selection(self):
        code, report = self.loom(names=[], ignored=[])
        self.assertEqual(code, 3, report)

    def test_rejects_a_module_without_a_listing(self):
        code, report = self.loom(names=[], ignored=[], module="grace_model")
        self.assertEqual(code, 3, report)
        code, report = self.ordinary(runnable=[], ignored=[])
        self.assertEqual(code, 3, report)
        missing = self.file("other", listing(["only_test"], "     Running tests/x.rs (target/debug/deps/x-0123abcd)"))
        code, report = self.select(
            "listing", "--cfg", "ordinary", "--crate", "kestrike", "--list", missing,
            "--ignored", self.file("none", ""),
        )
        self.assertEqual(code, 1, report)
        self.assertIn("absent", report["reason"])

    def test_rejects_an_omitted_control(self):
        names = [name for name in INVENTORY["loom"]["grace_model"]["tests"] if "negative_control" not in name]
        code, report = self.loom(names=names, module="grace_model")
        self.assertEqual(code, 1, report)
        self.assertIn("omits", report["reason"])

    def test_rejects_an_unexpected_ignore(self):
        declared = INVENTORY["loom"]["credit_model"]
        code, report = self.loom(ignored=declared["ignored"] + [declared["tests"][0]])
        self.assertEqual(code, 1, report)
        code, report = self.ordinary(ignored=INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"] + ["extra::ignored"])
        self.assertEqual(code, 1, report)

    def test_rejects_a_duplicate_name(self):
        declared = INVENTORY["loom"]["credit_model"]["tests"]
        code, report = self.loom(names=declared + [declared[0]])
        self.assertEqual(code, 1, report)
        self.assertIn("twice", report["reason"])

    def test_rejects_an_executed_count_below_declared_runnable(self):
        code, report = self.loom(output=f"{LOOM_HEADER}\n{summary(7, 0, 0)}\n")
        self.assertEqual(code, 4, report)
        code, report = self.loom(output=f"{LOOM_HEADER}\n{summary(0, 0, 1)}\n", module="writable_model")
        self.assertEqual(code, 4, report)

    def test_rejects_a_failure_or_a_nonzero_exit(self):
        code, report = self.loom(output=f"{LOOM_HEADER}\n{summary(7, 1, 0)}\n")
        self.assertEqual(code, 4, report)
        self.assertIn("failed 1", report["reason"])
        code, report = self.loom(output=f"{LOOM_HEADER}\n{LOOM_SUMMARY}\n", exit_code=101)
        self.assertEqual(code, 4, report)

    def test_rejects_a_malformed_or_missing_summary(self):
        code, report = self.loom(output=f"{LOOM_HEADER}\ntest result: ok. 6 passed; 0 failed\n")
        self.assertEqual(code, 4, report)
        self.assertIn("malformed", report["reason"])
        code, report = self.ordinary(output=f"{ORDINARY_HEADER}\n")
        self.assertEqual(code, 4, report)
        self.assertIn("no summary", report["reason"])

    def test_rejects_a_cancel_or_timeout_marker(self):
        output = f"{LOOM_HEADER}\n{LOOM_SUMMARY}\n##[error]The operation was canceled.\n"
        code, report = self.loom(output=output)
        self.assertEqual(code, 4, report)

    def test_an_input_that_is_a_link_a_pipe_or_oversized_is_refused_unread(self):
        """`read` opens with no link at the last component and without blocking, so a link and a FIFO are refused
        without a read, and a file over READ_BYTES is refused; a regular file reads with universal newlines."""
        regular = self.dir / "regular.txt"
        regular.write_bytes(b"a\r\nb\rc\n")
        self.assertEqual(select_tests.read(str(regular)), "a\nb\nc\n")
        (self.dir / "linked.txt").symlink_to(regular)
        os.mkfifo(self.dir / "pipe.txt")
        for name in ("linked.txt", "pipe.txt"):
            with self.subTest(name), self.assertRaisesRegex(select_tests.Refusal, "unreadable input"):
                select_tests.read(str(self.dir / name))
        with unittest.mock.patch.object(select_tests, "READ_BYTES", 4), self.assertRaisesRegex(select_tests.Refusal, "over 4 bytes"):
            select_tests.read(str(regular))

    def test_an_unknown_module_or_a_bad_input_is_a_tool_failure(self):
        code, report = self.select(
            "listing", "--cfg", "loom", "--module", "absent_model",
            "--list", self.file("l", listing(["a"], LOOM_HEADER)), "--ignored", self.file("i", listing([], LOOM_HEADER)),
        )
        self.assertEqual(code, 2, report)
        self.assertIn("not in the inventory", report["reason"])
        binary = self.dir / "binary"
        binary.write_bytes(b"\xff\xfe")
        code, report = self.select("listing", "--cfg", "loom", "--module", "credit_model", "--list", str(binary), "--ignored", str(binary))
        self.assertEqual(code, 2, report)
        self.assertIn("unreadable input", report["reason"])
        code, report = self.select(
            "listing", "--cfg", "ordinary", "--crate", "kestrike", "--target", "bogus",
            "--list", self.file("l", listing(ORDINARY_RUNNABLE, ORDINARY_HEADER)), "--ignored", self.file("i", ""),
        )
        self.assertEqual(code, 2, report)
        self.assertIn("not declared", report["reason"])
        broken = copy.deepcopy(COMMITTED)
        del broken["loom"]["credit_model"]["tests"]
        with self.assertRaises(select_tests.Refusal) as refused:
            select_tests.load_inventory(self.file("inventory.json", json.dumps(broken)))
        self.assertEqual(refused.exception.code, 2)
        self.assertIn("malformed inventory", str(refused.exception))
        with self.assertRaises(select_tests.Refusal) as refused:
            select_tests.load_inventory(self.file("inventory.json", "{"))
        self.assertIn("unreadable inventory", str(refused.exception))

    def test_the_committed_inventory_is_the_only_inventory(self):
        fabricated = {"loom": {"tiny": {"target": "tiny", "tests": ["tiny::one"], "ignored": []}}, "ordinary": {}}
        header = "     Running unittests src/lib.rs (target/debug/deps/tiny-0123abcd)"
        result = subprocess.run(
            [
                sys.executable, str(SCRIPT), "listing", "--cfg", "loom", "--module", "tiny",
                "--inventory", self.file("inventory.json", json.dumps(fabricated)),
                "--list", self.file("l", listing(["tiny::one"], header)), "--ignored", self.file("i", listing([], header)),
            ],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(result.returncode, 2, result.stdout)
        self.assertIn("unrecognized arguments: --inventory", result.stderr)
        self.assertEqual(result.stdout, "")
        self.assertEqual(select_tests.check_inventory(COMMITTED), None)
        result = subprocess.run(
            [
                sys.executable, str(SCRIPT), "listing", "--cfg", "ordinary",
                "--registry", self.file("registry.json", json.dumps({"rows": []})),
                "--list", self.file("l", listing(["tiny::one"], header)), "--ignored", self.file("i", listing([], header)),
            ],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(result.returncode, 2, result.stdout)
        self.assertIn("unrecognized arguments: --registry", result.stderr)
        self.assertEqual(result.stdout, "")

    def test_each_inventory_rule_refuses_a_malformed_inventory(self):
        def broken(edit):
            inventory = copy.deepcopy(COMMITTED)
            edit(inventory)
            return inventory

        edits = [
            lambda inv: inv["loom"]["credit_model"]["tests"].append(inv["loom"]["credit_model"]["tests"][0]),
            lambda inv: inv["loom"]["credit_model"].update(ignored=[]),
            lambda inv: inv["miri"].update(ignored=[]),
            lambda inv: inv["ordinary"]["kestrike"].pop("targets"),
            lambda inv: inv["ordinary"]["kestrike"].update(ignored={}),
            lambda inv: inv["ordinary"]["spdk-sys"]["targets"].append("kestrike"),
            lambda inv: inv.update(loom=[]),
            lambda inv: inv.pop("baseline"),
            lambda inv: inv.update(baseline="8677e86"),
            lambda inv: inv["ordinary"]["kestrike"]["required"].update(bogus={"modules": [], "tests": []}),
            lambda inv: inv["ordinary"]["kestrike"]["required"]["kestrike"].pop("modules"),
            lambda inv: inv["ordinary"]["kestrike"]["required"]["kestrike"]["modules"].append("oracle"),
            lambda inv: inv["ordinary"]["kestrike"]["required"]["sim_worker"].update(tests=[]),
            lambda inv: inv["ordinary"]["kestrike"]["required"]["sim_worker"].update(catalog="workspace"),
            lambda inv: inv.pop("asan"),
            lambda inv: inv["asan"].update(targets=[]),
            lambda inv: inv["asan"]["targets"].append("sim_worker"),
            lambda inv: inv["asan"]["targets"].append("another_target"),
            lambda inv: inv["asan"]["required"].pop("kestrike"),
            lambda inv: inv["asan"]["required"]["kestrike"].update(modules=[]),
            lambda inv: inv["asan"]["required"]["spdk_sys"]["tests"].append(inv["asan"]["required"]["spdk_sys"]["tests"][0]),
        ]
        for edit in edits:
            self.assertIsNotNone(select_tests.check_inventory(broken(edit)), edit)

    def test_rejects_an_undeclared_target(self):
        declared = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        other = "     Running tests/z.rs (target/debug/deps/z-0123abcd)"
        code, report = self.select(
            "listing", "--cfg", "ordinary", "--crate", "kestrike", "--target", "kestrike",
            "--list", self.file("l", listing(ORDINARY_RUNNABLE + declared, ORDINARY_HEADER) + listing(["z"], other)),
            "--ignored", self.file("i", listing(declared, ORDINARY_HEADER)),
        )
        self.assertEqual(code, 1, report)
        self.assertIn("undeclared targets", report["reason"])

    def test_a_loom_listing_names_one_binary(self):
        declared = INVENTORY["loom"]["credit_model"]
        other = "     Running unittests src/lib.rs (/tmp/loom-target/release/deps/other-0123abcd)"
        for list_text, ignored_text in [
            (listing(declared["tests"], LOOM_HEADER) + listing(["x"], other), listing(declared["ignored"], LOOM_HEADER)),
            (listing(declared["tests"], LOOM_HEADER), listing(declared["ignored"], LOOM_HEADER) + listing([], other)),
            (listing(declared["tests"], LOOM_HEADER), listing(declared["ignored"], other)),
        ]:
            code, report = self.select(
                "listing", "--cfg", "loom", "--module", "credit_model",
                "--list", self.file("l", list_text), "--ignored", self.file("i", ignored_text),
            )
            self.assertEqual(code, 1, report)
            self.assertIn("spans targets", report["reason"])

    def test_a_headerless_listing_is_a_tool_failure(self):
        declared = INVENTORY["loom"]["credit_model"]
        headed = listing(declared["tests"], LOOM_HEADER), listing(declared["ignored"], LOOM_HEADER)
        bare = listing(declared["tests"]), listing(declared["ignored"])
        for list_text, ignored_text in [bare, (headed[0], bare[1]), (bare[0], headed[1])]:
            code, report = self.select(
                "run", "--cfg", "loom", "--module", "credit_model",
                "--list", self.file("l", list_text), "--ignored", self.file("i", ignored_text),
                "--output", self.file("o", f"running 6 tests\n{LOOM_SUMMARY}\n"), "--exit", "0",
            )
            self.assertEqual(code, 2, report)
            self.assertIn("before any Running header", report["reason"])
        ignored = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        code, report = self.select(
            "listing", "--cfg", "ordinary", "--crate", "kestrike", "--target", "kestrike",
            "--list", self.file("l", listing(ORDINARY_RUNNABLE + ignored)), "--ignored", self.file("i", listing(ignored)),
        )
        self.assertEqual(code, 2, report)
        self.assertIn("before any Running header", report["reason"])

    def test_each_cancel_or_timeout_marker_refuses_the_run(self):
        markers = [
            "##[error]The operation was canceled.",
            "##[error]The job running on runner x has exceeded the maximum execution time and timed out.",
            "error: test failed, to rerun pass `-p kestrike --lib` (signal: 9, SIGKILL: kill)",
            "  process didn't exit successfully: `kestrike-9b91` (signal: 15, SIGTERM: termination signal)",
            "Killed",
            "Terminated",
        ]
        for marker in markers:
            code, report = self.loom(output=f"{LOOM_HEADER}\n{LOOM_SUMMARY}\n{marker}\n")
            self.assertEqual(code, 4, marker)
            self.assertIn("cancel or timeout", report["reason"])

    def test_each_registry_cause_repeats_its_source_ignore_attribute(self):
        self.maxDiff = None
        source, interpreted, unexplained = Counter(), Counter(), []
        for path in sorted((ROOT / "crates").rglob("*.rs")):
            if "target" in path.relative_to(ROOT).parts:
                continue
            text = path.read_text(encoding="utf-8")
            for cause, name in IGNORE_ATTRIBUTE.findall(text):
                source[(name, re.sub(r"\\(.)", r"\1", cause))] += 1
            found = MIRI_IGNORE_ATTRIBUTE.findall(text)
            if len(re.findall(r"cfg_attr\(\s*miri,\s*ignore", text)) != len(found):
                unexplained.append(str(path.relative_to(ROOT)))
            for cause, name in found:
                interpreted[(name, re.sub(r"\\(.)", r"\1", cause))] += 1
        self.assertEqual(unexplained, [], "cfg_attr(miri, ignore) attributes without cause text on a test fn")
        # Under the interpreter a test keeps its ordinary ignore text, which takes precedence over a miri attribute.
        kestrike = {row["id"].rsplit("::", 1)[-1]: row["cause"] for row in REGISTRY["rows"] if row["cfg"] == "ordinary" and row["target"] == "kestrike"}
        effective = Counter(interpreted)
        for (name, cause), count in source.items():
            if kestrike.get(name) == cause:
                effective[(name, cause)] += count
        for cfg, expected in (("ordinary", source), ("miri", effective)):
            cfgs = (cfg, "loom", "asan") if cfg == "ordinary" else (cfg,)
            registered = Counter((row["id"].rsplit("::", 1)[-1], row["cause"]) for row in REGISTRY["rows"] if row["cfg"] in cfgs)
            self.assertEqual(
                (sorted((registered - expected).elements()), sorted((expected - registered).elements())), ([], []),
                f"{cfg}: (registry causes without a matching source ignore text, source ignore texts without a matching row)",
            )

    def test_the_miri_registry_rows_repeat_the_ordinary_class_of_an_ordinary_ignore(self):
        ordinary = {row["id"]: row for row in REGISTRY["rows"] if row["cfg"] == "ordinary" and row["target"] == "kestrike"}
        for row in REGISTRY["rows"]:
            if row["cfg"] == "miri" and row["id"] in ordinary:
                self.assertEqual((row["class"], row["cause"]), (ordinary[row["id"]]["class"], ordinary[row["id"]]["cause"]), row["id"])
            elif row["cfg"] == "miri":
                self.assertIn(row["class"], {"interpreter-exclusion", "brittle-bound"}, row["id"])

    def miri(self, names=None, ignored=None, output=None, exit_code=0, header=MIRI_HEADER):
        declared = INVENTORY["miri"]
        names = declared["tests"] + declared["ignored"] if names is None else names
        ignored = declared["ignored"] if ignored is None else ignored
        args = [
            "run" if output is not None else "listing", "--cfg", "miri",
            "--list", self.file("list", listing(names, header)),
            "--ignored", self.file("ignored", listing(ignored, header)),
        ]
        if output is not None:
            args += ["--output", self.file("output", output), "--exit", str(exit_code)]
        return self.select(*args)

    def miri_run(self, ran=None, failed=(), filtered=None, tail=""):
        declared = INVENTORY["miri"]
        ran = declared["tests"] if ran is None else ran
        filtered = len(declared["ignored"]) if filtered is None else filtered
        lines = [f"test {name}{' - should panic' if 'nic_tests' in name else ''} ... {'FAILED' if name in failed else 'ok'}" for name in ran]
        passed = len(ran) - len(failed)
        return f"{MIRI_HEADER}\n\nrunning {len(ran)} tests\n" + "\n".join(lines) + f"\n\n{summary(passed, len(failed), 0, filtered)}\n{tail}"

    def test_accepts_the_scoped_miri_selection_and_its_run(self):
        code, report = self.miri()
        self.assertEqual(code, 0, report)
        counts = report["targets"]["kestrike"]
        declared = INVENTORY["miri"]
        selected, ignored = len(declared["tests"]), len(declared["ignored"])
        self.assertEqual((counts["selected"], counts["runnable"], counts["interpreter_ignored"]), (selected, selected, ignored))
        code, report = self.miri(output=self.miri_run())
        self.assertEqual(code, 0, report)
        self.assertEqual(report["targets"]["kestrike"]["executed"], selected)

    def test_a_miri_selection_refuses_a_missing_duplicate_or_ignored_id_and_zero_selection(self):
        declared = INVENTORY["miri"]
        code, report = self.miri(names=declared["tests"][1:] + declared["ignored"])
        self.assertEqual(code, 1, report)
        self.assertIn(f"omits selected tests ['{declared['tests'][0]}']", report["reason"])
        code, report = self.miri(names=declared["tests"] + declared["tests"][:1] + declared["ignored"])
        self.assertEqual(code, 1, report)
        self.assertIn("twice", report["reason"])
        code, report = self.miri(ignored=declared["ignored"] + declared["tests"][:1])
        self.assertEqual(code, 1, report)
        self.assertIn("without a registry row", report["reason"])
        code, report = self.miri(names=[], ignored=[])
        self.assertEqual(code, 3, report)
        registry = copy.deepcopy(REGISTRY)
        registry["rows"].append({"cfg": "miri", "target": "kestrike", "id": declared["tests"][0], "class": "interpreter-exclusion", "cause": "a selected ignore"})
        with unittest.mock.patch.object(select_tests, "REGISTRY", self.file("registry.json", json.dumps(registry))), \
                contextlib.redirect_stdout(io.StringIO()) as stdout:
            code = select_tests.main([
                "listing", "--cfg", "miri",
                "--list", self.file("list", listing(declared["tests"] + declared["ignored"], MIRI_HEADER)),
                "--ignored", self.file("ignored", listing(declared["ignored"] + declared["tests"][:1], MIRI_HEADER)),
            ])
        try:
            report = json.loads(stdout.getvalue())
        except ValueError:
            self.fail(f"no JSON report: {stdout.getvalue()!r}")
        self.assertEqual(code, 1, report)
        self.assertIn(f"the miri cfg selects tests the interpreter ignores: ['{declared['tests'][0]}']", report["reason"])

    def test_a_miri_selection_reconciles_the_whole_interpreter_ignore_list(self):
        declared = INVENTORY["miri"]
        code, report = self.miri(ignored=declared["ignored"][1:])
        self.assertEqual(code, 1, report)
        self.assertIn("absent from the --ignored listing", report["reason"])
        code, report = self.miri(names=declared["tests"] + declared["ignored"] + ["storage::extra_tests::an_unregistered_ignore"],
                                 ignored=declared["ignored"] + ["storage::extra_tests::an_unregistered_ignore"])
        self.assertEqual(code, 1, report)
        self.assertIn("without a registry row", report["reason"])
        registry = copy.deepcopy(REGISTRY)
        registry["rows"].append({"cfg": "miri", "target": "kestrike", "id": "storage::extra_tests::a_stale_row", "class": "interpreter-exclusion", "cause": "a stale cause"})
        code, report = self.judged_with_registry(self.file("registry.json", json.dumps(registry)), cfg="miri")
        self.assertEqual(code, 1, report)
        self.assertIn("declares ignores absent from the --ignored listing ['storage::extra_tests::a_stale_row']", report["reason"])

    def sweep(self, blocks=None, exit_code=0, tail="", edit=lambda text: text):
        """Judge a many-seeds run of `blocks`, or of every seed, with `tail` behind it, as `edit` returns its text."""
        declared, sweep = INVENTORY["miri"], INVENTORY["miri_sweep"]
        lines = [MIRI_HEADER]
        for seed, ran in (blocks if blocks is not None else [(seed, sweep["tests"]) for seed in range(sweep["seeds"])]):
            lines += [f"Trying seed: {seed}", "", f"running {len(ran)} tests", *(f"test {name} ... ok" for name in ran),
                      "", summary(len(ran), 0, 0, len(declared["ignored"]) + len(sweep["tests"]) - len(ran)), ""]
        return self.select(
            "run", "--cfg", "miri-sweep",
            "--list", self.file("list", listing(sweep["tests"] + declared["ignored"], MIRI_HEADER)),
            "--ignored", self.file("ignored", listing(declared["ignored"], MIRI_HEADER)),
            "--output", self.file("output", edit("\n".join(lines) + "\n" + tail)), "--exit", str(exit_code),
        )

    def test_a_complete_sweep_credits_every_kernel_at_every_seed(self):
        sweep = INVENTORY["miri_sweep"]
        self.assertEqual((len(sweep["tests"]), sweep["seeds"]), (3, 64))
        self.assertTrue(all(name.rsplit("::", 1)[-1].startswith("miri_weak_memory_") for name in sweep["tests"]))
        code, report = self.sweep()
        self.assertEqual(code, 0, report)
        self.assertEqual((report["targets"]["kestrike"]["executed"], report["targets"]["kestrike"]["seeds"]), (192, 64))

    def test_a_sweep_refuses_a_partial_range_a_wrong_id_a_failing_seed_or_an_unsupported_operation(self):
        sweep = INVENTORY["miri_sweep"]
        every = [(seed, sweep["tests"]) for seed in range(sweep["seeds"])]
        other = "storage::weak_memory_tests::miri_weak_memory_another_kernel"
        for blocks, tail, code, reason in (
            (every[:-1], "", 4, "covered seeds"),
            (every[:-1] + [(62, sweep["tests"])], "", 4, "covered seeds"),
            (every[:5] + [(5, sweep["tests"][:2] + [other])] + every[6:], "", 4, "seed 5:"),
            (every[:7] + [(7, sweep["tests"][:2] + sweep["tests"][:1])] + every[8:], "", 4, "seed 7:"),
            (every[:63], "Trying seed: 63\n##[error]The operation was canceled.\n", 4, "cancel or timeout"),
            (every[:63], "Trying seed: 63\n", 4, "seed 63:"),
            (every[:10], "FAILING SEED: 10\n", 4, "seed 10 failed"),
            (every[:3], "error: unsupported operation: can't call foreign function `x` on OS `linux`\n", 2, "unsupported operation"),
        ):
            with self.subTest(reason=reason):
                got, report = self.sweep(blocks, tail=tail)
                self.assertEqual(got, code, report)
                self.assertIn(reason, report["reason"])
        got, report = self.sweep(exit_code=101)
        self.assertEqual(got, 4, report)

    def test_a_miri_run_refuses_a_failure_omission_truncation_or_cancel(self):
        declared = INVENTORY["miri"]
        nic = next(name for name in declared["tests"] if "nic_tests" in name)
        for output, reason in (
            (self.miri_run(failed=[nic]), "failed 1 tests"),
            (self.miri_run(ran=declared["tests"][1:] + declared["tests"][1:2]), "omits listed executed tests"),
            (self.miri_run(filtered=0), f"filtered out 0 tests, expected {len(declared['ignored'])}"),
            (self.miri_run().rsplit("test result:", 1)[0], "produced 0 summaries"),
            (self.miri_run(tail="##[error]The operation was canceled.\n"), "cancel or timeout"),
        ):
            with self.subTest(reason=reason):
                code, report = self.miri(output=output)
                self.assertEqual(code, 4, report)
                self.assertIn(reason, report["reason"])
        code, report = self.miri(output=self.miri_run(), exit_code=101)
        self.assertEqual(code, 4, report)

    def registry(self, edit):
        registry = copy.deepcopy(REGISTRY)
        edit(registry["rows"])
        return self.file("registry.json", json.dumps(registry))

    def with_registry(self, registry, today="2026-10-09"):
        declared = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        ignored = select_tests.parse_listing(listing(declared, ORDINARY_HEADER), "--ignored")
        try:
            rows = select_tests.load_registry(registry, INVENTORY["baseline"])
            gaps = select_tests.judge_registry(rows, ("ordinary",), None, ignored, date.fromisoformat(today))
        except select_tests.Refusal as refusal:
            return refusal.code, {"reason": str(refusal), "policy_gaps": []}
        return 0, {"reason": None, "policy_gaps": gaps}

    def test_an_ignore_without_a_registry_row_fails(self):
        code, report = self.with_registry(self.registry(lambda rows: rows.pop(
            next(at for at, row in enumerate(rows) if row["cfg"] == "ordinary" and row["id"] == "storage::churn_tests::churn_replay"))))
        self.assertEqual(code, 1, report)
        self.assertIn("without a registry row", report["reason"])

    def test_the_registry_records_the_inventory_baseline(self):
        self.assertEqual(REGISTRY["baseline"], INVENTORY["baseline"])
        document = copy.deepcopy(REGISTRY)
        document["baseline"] = "0123456789abcdef0123456789abcdef01234567"
        code, report = self.with_registry(self.file("registry.json", json.dumps(document)))
        self.assertEqual(code, 1, report)
        self.assertIn("records baseline 0123456789abcdef0123456789abcdef01234567, the inventory", report["reason"])
        for baseline in ("8677e862", 7, None):
            document["baseline"] = baseline
            code, report = self.with_registry(self.file("registry.json", json.dumps(document)))
            self.assertEqual(code, 2, report)
            self.assertIn("40-digit lowercase hexadecimal", report["reason"])
        del document["baseline"]
        code, report = self.with_registry(self.file("registry.json", json.dumps(document)))
        self.assertEqual(code, 2, report)
        self.assertIn("unreadable registry", report["reason"])
        document["baseline"] = "0123456789abcdef0123456789abcdef01234567"
        code, report = self.judged_with_registry(self.file("registry.json", json.dumps(document)))
        self.assertEqual(code, 1, report)
        self.assertIn("records baseline 0123456789abcdef0123456789abcdef01234567, the inventory", report["reason"])

    def judged_with_registry(self, registry, cfg="ordinary"):
        """Run the script's judgment in process against another registry path, as `judge` wires it."""
        if cfg == "miri":
            declared = INVENTORY["miri"]
            argv = [
                "listing", "--cfg", "miri",
                "--list", self.file("list", listing(declared["tests"] + declared["ignored"], MIRI_HEADER)),
                "--ignored", self.file("ignored", listing(declared["ignored"], MIRI_HEADER)),
            ]
        else:
            declared = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
            argv = [
                "listing", "--cfg", "ordinary", "--crate", "kestrike", "--target", "kestrike",
                "--list", self.file("list", listing(ORDINARY_RUNNABLE + declared, ORDINARY_HEADER)),
                "--ignored", self.file("ignored", listing(declared, ORDINARY_HEADER)),
            ]
        with unittest.mock.patch.object(select_tests, "REGISTRY", registry), \
                contextlib.redirect_stdout(io.StringIO()) as stdout:
            code = select_tests.main(argv)
        try:
            return code, json.loads(stdout.getvalue())
        except ValueError:
            self.fail(f"no JSON report: {stdout.getvalue()!r}")

    def test_the_put_and_upload_census_holds(self):
        sources = {module: (ROOT / "crates/kestrike/src" / path).read_text(encoding="utf-8") for module, path in PUT_SOURCES.items()}
        self.assertEqual(put_census_problems(REGISTRY, sources), [])

    def test_a_registered_put_ignore_satisfies_the_census(self):
        name = "net::put_tests::a_put_that_flakes"
        cause = "flaky: the PUT races its own retry"
        registry = copy.deepcopy(REGISTRY)
        registry["rows"].append({"cfg": "ordinary", "target": "kestrike", "id": name, "class": "flaky-quarantine", "cause": cause})
        sources = {"net::put_tests::": f'#[test]\n#[ignore = "{cause}"]\nfn a_put_that_flakes() {{}}\n', "net::upload_tests::": ""}
        self.assertEqual(put_census_problems(registry, sources), [])
        unregistered = dict(sources, **{"net::upload_tests::": f'#[ignore = "{cause}"]\nfn an_upload_that_flakes() {{}}\n'})
        self.assertIn("disagree", put_census_problems(registry, unregistered)[0])
        bare = dict(sources, **{"net::upload_tests::": "#[ignore]\nfn an_upload_that_flakes() {}\n"})
        self.assertEqual(
            put_census_problems(registry, bare),
            ["net::upload_tests:: carries an ignore attribute without cause text on a test fn"],
        )

    def test_a_put_ignore_outside_the_quarantine_fails_the_census(self):
        # The nightly job repeats flaky-quarantine rows, so an ignored PUT or
        # upload test takes that class.
        name = "net::put_tests::a_put_that_replays"
        cause = "replays a captured trace; run on demand"
        registry = copy.deepcopy(REGISTRY)
        registry["rows"].append({"cfg": "ordinary", "target": "kestrike", "id": name, "class": "diagnostic-replay", "cause": cause})
        sources = {"net::put_tests::": f'#[test]\n#[ignore = "{cause}"]\nfn a_put_that_replays() {{}}\n', "net::upload_tests::": ""}
        self.assertEqual(
            put_census_problems(registry, sources),
            [f"{name} is diagnostic-replay; an ignored PUT or upload test is flaky-quarantine so the nightly job repeats it"],
        )

    def test_a_row_with_two_classes_or_an_unknown_class_fails(self):
        def second_class(rows):
            row = next(row for row in rows if row["cfg"] == "ordinary" and row["id"] == "storage::churn_tests::churn_replay")
            rows.append(dict(row, **{"class": "brittle-bound"}))

        code, report = self.with_registry(self.registry(second_class))
        self.assertEqual(code, 1, report)
        self.assertIn("twice", report["reason"])
        code, report = self.with_registry(self.registry(lambda rows: rows.append(dict(rows[0]))))
        self.assertEqual(code, 1, report)
        code, report = self.with_registry(self.registry(lambda rows: rows[0].pop("cause")))
        self.assertEqual(code, 2, report)
        code, report = self.with_registry(self.registry(
            lambda rows: rows[0].update(**{"class": ["hardware-privileged", "flaky-quarantine"]})))
        self.assertEqual(code, 1, report)
        def relabel(rows):
            row = next(row for row in rows if row["class"] == "hardware-privileged")
            row.update({"class": "flaky-quarantine", "recipe": "python3 scripts/reproduce-test.py"})

        code, report = self.with_registry(self.registry(relabel))
        self.assertEqual(code, 1, report)
        self.assertIn("states no flakiness", report["reason"])
        code, report = self.with_registry(self.registry(lambda rows: rows[0].update(**{"class": "flaky"})))
        self.assertEqual(code, 1, report)

    def test_flaky_rows_without_ticket_expiry_or_recipe_are_policy_gaps(self):
        def quarantine(**fields):
            def edit(rows):
                row = next(row for row in rows if row["cfg"] == "ordinary" and row["id"] == "storage::churn_tests::churn_replay")
                row.update({"class": "flaky-quarantine", "cause": "flaky: replay timing", "recipe": "r",
                            "ticket": "#1", "date": "2026-10-01",
                            "expiry": "2026-12-01", "first_failure": "run 1"}, **fields)
            return self.registry(edit)

        code, report = self.with_registry(quarantine())
        self.assertEqual((code, report["policy_gaps"]), (0, []))
        code, report = self.with_registry(quarantine(ticket=None, recipe=None))
        self.assertEqual(code, 0, report)
        self.assertEqual(report["policy_gaps"], ["storage::churn_tests::churn_replay lacks text for ticket, recipe"])
        code, report = self.with_registry(quarantine(), today="2027-01-01")
        self.assertEqual(code, 0, report)
        self.assertIn("expired on 2026-12-01", report["policy_gaps"][0])
        code, report = self.with_registry(quarantine(expiry="2027-03-01"))
        self.assertIn("more than 90 days", report["policy_gaps"][0])
        code, report = self.with_registry(quarantine(expiry="never"))
        self.assertIn("ISO date", report["policy_gaps"][0])
        code, report = self.with_registry(quarantine(date="2027-09-01", expiry="2027-08-31"))
        self.assertIn("dated 2027-09-01, after 2026-10-09", report["policy_gaps"][0])
        code, report = self.with_registry(quarantine(date="2026-10-01", expiry="2026-09-30"))
        self.assertIn("before its date 2026-10-01", report["policy_gaps"][0])
        typed = quarantine(ticket=1, date=20261001, expiry=20261201, recipe=["r"], first_failure={"run": 1})
        code, report = self.with_registry(typed)
        self.assertEqual(
            report["policy_gaps"],
            ["storage::churn_tests::churn_replay lacks text for ticket, date, expiry, recipe, first_failure"],
        )

    def test_a_registry_row_answers_only_for_its_own_target(self):
        def move(rows):
            row = next(row for row in rows if row["cfg"] == "ordinary" and row["id"] == "storage::churn_tests::churn_replay")
            row["target"] = "kernel_tools"

        code, report = self.with_registry(self.registry(move))
        self.assertEqual(code, 1, report)
        self.assertIn("without a registry row", report["reason"])

    def test_a_loom_run_without_a_known_module_is_a_tool_failure(self):
        declared = INVENTORY["loom"]["credit_model"]
        for module in ([], ["--module", "nope"]):
            code, report = self.select(
                "listing", "--cfg", "loom", *module,
                "--list", self.file("l", listing(declared["tests"], LOOM_HEADER)),
                "--ignored", self.file("i", listing(declared["ignored"], LOOM_HEADER)),
            )
            self.assertEqual(code, 2, report)

    def test_a_removed_module_declaration_cannot_pass_with_fewer_tests(self):
        declared = INVENTORY["loom"]["credit_model"]
        code, report = self.loom(names=declared["tests"][:-1])
        self.assertEqual(code, 1, report)
        code, report = self.loom(output=f"{LOOM_HEADER}\n{summary(7, 0, 0)}\n")
        self.assertEqual(code, 4, report)

    def test_rejects_an_undeclared_listed_test(self):
        code, report = self.loom(names=INVENTORY["loom"]["credit_model"]["tests"] + ["storage::credit_model::extra"])
        self.assertEqual(code, 1, report)
        self.assertIn("undeclared tests", report["reason"])

    def test_rejects_a_declared_ignore_that_runs(self):
        declared = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        code, report = self.ordinary(ignored=declared[:-1])
        self.assertEqual(code, 1, report)
        self.assertIn("absent from the --ignored listing", report["reason"])

    def test_rejects_an_ignore_outside_the_listing_or_its_targets(self):
        declared = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        args = [
            "listing", "--cfg", "ordinary", "--crate", "kestrike", "--target", "kestrike",
            "--list", self.file("list", listing(ORDINARY_RUNNABLE + declared[:-1], ORDINARY_HEADER)),
            "--ignored", self.file("ignored", listing(declared, ORDINARY_HEADER)),
        ]
        code, report = self.select(*args)
        self.assertEqual(code, 1, report)
        stray = listing(declared, ORDINARY_HEADER) + listing(["x"], "     Running tests/y.rs (target/debug/deps/y-0123abcd)")
        args[-1] = self.file("ignored", stray)
        args[-3] = self.file("list", listing(ORDINARY_RUNNABLE + declared, ORDINARY_HEADER))
        code, report = self.select(*args)
        self.assertEqual(code, 1, report)

    def test_rejects_an_ignored_count_that_differs_from_the_declared_one(self):
        code, report = self.loom(output=f"{LOOM_HEADER}\n{summary(CREDIT_MODEL_TESTS, 0, 1)}\n")
        self.assertEqual(code, 4, report)
        self.assertIn("ignored 1, declared 0", report["reason"])

    def test_rejects_an_executed_count_above_declared_runnable(self):
        code, report = self.loom(output=f"{LOOM_HEADER}\n{summary(CREDIT_MODEL_TESTS + 1, 0, 0)}\n")
        self.assertEqual(code, 4, report)
        self.assertIn(f"executed {CREDIT_MODEL_TESTS + 1} of {CREDIT_MODEL_TESTS} runnable", report["reason"])

    def test_rejects_summaries_from_another_target(self):
        other = "     Running tests/x.rs (target/debug/deps/x-0123abcd)"
        code, report = self.loom(output=f"{LOOM_HEADER}\n{LOOM_SUMMARY}\n{other}\n{summary(1, 0, 0)}\n")
        self.assertEqual(code, 4, report)
        code, report = self.loom(output=f"{LOOM_HEADER}\n{summary(3, 0, 1)}\n{summary(3, 0, 1)}\n")
        self.assertEqual(code, 4, report)
        code, report = self.loom(output=f"{other}\n{LOOM_SUMMARY}\n")
        self.assertEqual(code, 4, report)
        code, report = self.ordinary(output=f"{ORDINARY_HEADER}\n{summary(2, 0, 16)}\n{other}\n{summary(1, 0, 0)}\n")
        self.assertEqual(code, 4, report)
        self.assertIn("unlisted targets", report["reason"])

    def test_rejects_a_repeated_ordinary_summary(self):
        repeated = f"{ORDINARY_HEADER}\n{summary(1, 0, 16)}\n{ORDINARY_HEADER}\n{summary(1, 0, 0)}\n"
        code, report = self.ordinary(output=repeated)
        self.assertEqual(code, 4, report)
        self.assertIn("2 summaries", report["reason"])

    def test_rejects_a_filtered_ordinary_run(self):
        # The same --skip on both listings and the run drops a runnable test
        # from each, so listed and executed still agree; only the summary's
        # filtered-out count exposes the omission.
        skipped = f"{ORDINARY_HEADER}\n{summary(len(ORDINARY_RUNNABLE) - 1, 0, len(ORDINARY_IGNORED), filtered=1)}\n"
        code, report = self.ordinary(runnable=ORDINARY_RUNNABLE[1:], output=skipped)
        self.assertEqual(code, 4, report)
        self.assertIn("filtered out 1", report["reason"])
        code, report = self.ordinary(output=ordinary_run())
        self.assertEqual(code, 0, report)
        self.assertEqual(report["targets"]["kestrike"]["filtered"], 0)
        code, report = self.loom(output=loom_run())
        self.assertEqual(code, 0, report)
        self.assertEqual(report["targets"]["credit_model"]["filtered"], 1484)

    def test_a_loom_listing_names_the_declared_binary(self):
        other = LOOM_HEADER.replace("kestrike-", "not_the_kestrike-")
        declared = INVENTORY["loom"]["credit_model"]
        code, report = self.select(
            "run", "--cfg", "loom", "--module", "credit_model",
            "--list", self.file("l", listing(declared["tests"], other)),
            "--ignored", self.file("i", listing(declared["ignored"], other)),
            "--output", self.file("o", loom_run(header=other)), "--exit", "0",
        )
        self.assertEqual(code, 1, report)
        self.assertIn("names binary not_the_kestrike", report["reason"])

    def test_a_loom_run_executes_the_listed_tests(self):
        count = len(INVENTORY["loom"]["publication_model"]["tests"])
        witness = [f"storage::witness_tests::case_{index}" for index in range(count)]
        output = f"{LOOM_HEADER}\n{outcomes(witness)}{summary(count, 0, 0, 1488)}\n"
        code, report = self.loom(output=output, module="publication_model")
        self.assertEqual(code, 4, report)
        self.assertIn("executed tests outside the listing", report["reason"])
        code, report = self.loom(output=f"{LOOM_HEADER}\n{LOOM_SUMMARY}\n")
        self.assertEqual(code, 4, report)
        self.assertIn(f"0 executed outcomes for a summary of {CREDIT_MODEL_TESTS}", report["reason"])
        code, report = self.loom(output=loom_run("publication_model"), module="publication_model")
        self.assertEqual(code, 0, report)

    def test_a_listing_needs_its_test_count_footer(self):
        declared = INVENTORY["loom"]["publication_model"]
        killed = (
            f"{LOOM_HEADER}\nKilled\n"
            "error: test failed, to rerun pass `-p kestrike --lib` (signal: 9, SIGKILL: kill)\n"
        )
        code, report = self.select(
            "listing", "--cfg", "loom", "--module", "publication_model",
            "--list", self.file("l", listing(declared["tests"], LOOM_HEADER)), "--ignored", self.file("i", killed),
        )
        self.assertEqual(code, 2, report)
        self.assertIn("footer", report["reason"])
        count = len(declared["tests"])
        short = listing(declared["tests"], LOOM_HEADER).replace(f"{count} tests", f"{count - 1} tests")
        code, report = self.select(
            "listing", "--cfg", "loom", "--module", "publication_model",
            "--list", self.file("l", short), "--ignored", self.file("i", listing([], LOOM_HEADER)),
        )
        self.assertEqual(code, 2, report)
        self.assertIn(f"counts {count - 1}", report["reason"])

    def test_a_missing_ignored_capture_is_a_tool_failure(self):
        kernel = "     Running tests/kernel_tools.rs (target/debug/deps/kernel_tools-0123abcd)"
        loom = INVENTORY["loom"]["writable_model"]
        for ignored_text in ["", "error: could not execute process `kernel_tools-0123abcd` (never executed)\n"]:
            code, report = self.select(
                "listing", "--cfg", "ordinary", "--crate", "kestrike", "--target", "kernel_tools",
                "--list", self.file("l", listing(["a_missing_tool_is_not_found"], kernel)),
                "--ignored", self.file("i", ignored_text),
            )
            self.assertEqual(code, 2, report)
            self.assertIn("lacks targets", report["reason"])
            code, report = self.select(
                "listing", "--cfg", "loom", "--module", "writable_model",
                "--list", self.file("l", listing(loom["tests"], LOOM_HEADER)),
                "--ignored", self.file("i", ignored_text),
            )
            self.assertEqual(code, 2, report)
            self.assertIn("lacks targets", report["reason"])

    def test_a_worker_listing_without_its_cases_is_refused_beside_a_listed_library(self):
        declared = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        library = listing(ORDINARY_RUNNABLE + declared, ORDINARY_HEADER)
        base = [
            "listing", "--cfg", "ordinary", "--crate", "kestrike", "--target", "kestrike", "--target", "sim_worker",
            "--ignored", self.file("i", listing(declared, ORDINARY_HEADER) + listing(WORKER_IGNORED, WORKER_HEADER)),
        ]
        code, report = self.select(*base, "--list", self.file("l", library + listing(WORKER_IGNORED, WORKER_HEADER)))
        self.assertEqual(code, 1, report)
        self.assertIn("sim_worker lists no runnable test of required modules", report["reason"])
        code, report = self.select(*base, "--list", self.file("l", library + listing(WORKER_CASES + WORKER_IGNORED, WORKER_HEADER)))
        self.assertEqual(code, 0, report)
        witnesses = report["targets"]["sim_worker"]["witnesses"]
        self.assertEqual(witnesses["controls"], sorted(WORKER_REQUIRED["tests"]))
        self.assertTrue(all(witnesses["runnable_modules"].values()), witnesses)

    def test_every_required_worker_witness_names_a_case(self):
        text = (ROOT / "crates/kestrike/src/worker.rs").read_text(encoding="utf-8")
        for module in WORKER_REQUIRED["modules"]:
            self.assertIn(f'"{module}::', text, module)
        for name in WORKER_REQUIRED["tests"]:
            self.assertIn(f'"{name}"', text, name)

    def test_the_worker_target_refuses_zero_selection_and_a_cut_run(self):
        header = WORKER_HEADER
        names = WORKER_CASES
        base = ["--cfg", "ordinary", "--crate", "kestrike", "--target", "sim_worker"]
        only_ignored = self.file("e", listing(WORKER_IGNORED, header))
        code, report = self.select("listing", *base, "--list", only_ignored, "--ignored", only_ignored)
        self.assertEqual(code, 3, report)
        listed, ignored = self.file("l", listing(names + WORKER_IGNORED, header)), self.file("i", listing(WORKER_IGNORED, header))
        run = ["run", *base, "--list", listed, "--ignored", ignored]
        complete = f"{header}\n{outcomes(names, WORKER_IGNORED)}{summary(len(names), 0, len(WORKER_IGNORED))}\n"
        code, report = self.select(*run, "--output", self.file("o", complete), "--exit", "0")
        self.assertEqual(code, 0, report)
        for cut, exit_code in [(f"{header}\n{outcomes(names)}", "124"), (f"{header}\n{outcomes(names[:1])}", "130")]:
            code, report = self.select(*run, "--output", self.file("o", cut), "--exit", exit_code)
            self.assertNotEqual(code, 0, report)
            self.assertFalse(report["credited"], report)

    def qualified(self, lane, names=None, ignored=None, output=None, exit_code=0, header=None):
        """Judge LANE's listing, or its run when OUTPUT is given, over a listing of the lane's target."""
        names = QUALIFIED_LISTED[lane] if names is None else names
        ignored = QUALIFIED_IGNORED[lane] if ignored is None else ignored
        header = QUALIFIED_HEADERS[lane] if header is None else header
        args = [
            "run" if output is not None else "listing", "--cfg", "qualified", "--module", lane,
            "--list", self.file("list", listing(names, header)),
            "--ignored", self.file("ignored", listing(ignored, header)),
        ]
        if output is not None:
            args += ["--output", self.file("output", output), "--exit", str(exit_code)]
        return self.select(*args)

    def qualified_output(self, lane, ran=None, failed=(), filtered=None, tail="", lines=None):
        """A run of LANE's selection by exact ID that prints every row's sample lines, or LINES."""
        selection = select_tests.selection_of(INVENTORY["qualified"][lane])
        ran = selection if ran is None else ran
        filtered = len(QUALIFIED_LISTED[lane]) - len(selection) if filtered is None else filtered
        lines = [line for row in INVENTORY["qualified"][lane]["rows"] for line in ROW_LINES[row["id"]]] if lines is None else lines
        passed = len(ran) - len(failed)
        return (f"{QUALIFIED_HEADERS[lane]}\n\nrunning {len(ran)} tests\n{placed_outcomes(lane, ran, lines, failed)}"
                f"\n{summary(passed, len(failed), 0, filtered)}\n{tail}")

    GUEST_HEADER = "     Running unittests src/lib.rs (guest/kestrike-0123456789abcdef)"

    def qemu(self, names=None, ignored=None, output=None, exit_code=0, header=GUEST_HEADER):
        """Judge the guest lane's listings: the host's kestrike listing (its ordinary ignores among `names`) and,
        with `output`, the guest console as the run."""
        names = ORDINARY_RUNNABLE + ORDINARY_IGNORED if names is None else names
        ignored = ORDINARY_IGNORED if ignored is None else ignored
        args = [
            "run" if output is not None else "listing", "--cfg", "qemu",
            "--list", self.file("list", listing(names, header)),
            "--ignored", self.file("ignored", listing(ignored, header)),
        ]
        if output is not None:
            args += ["--output", self.file("output", output), "--exit", str(exit_code)]
        return self.select(*args)

    def qemu_output(self, ran=None, failed=(), filtered=None, tail=""):
        """A guest console as libtest prints it under --nocapture: each case named before its reports, and its
        outcome alone on a later line."""
        ran = INVENTORY["qemu"]["tests"] if ran is None else ran
        filtered = len(ORDINARY_RUNNABLE) + len(ORDINARY_IGNORED) - 1 if filtered is None else filtered
        passed = len(ran) - len(failed)
        cases = "".join(f"test {name} ... guest-binder: default refused\nguest-binder: bound\n[    4.0] nvme nvme0: pci function\n"
                        f"guest-binder: released\n{'FAILED' if name in failed else 'ok'}\n" for name in ran)
        return (f"{self.GUEST_HEADER}\n[    0.000000] Linux version 6.12.0\nguest-binder: ready kernel=6.12.0\nrunning {len(ran)} tests\n"
                f"{cases}\n{summary(passed, len(failed), 0, filtered)}\nguest-binder: exit 0\n{tail}")

    def test_a_summary_whose_status_disagrees_with_its_failed_count_is_an_execution_mismatch(self):
        for status, failed in (("FAILED", 0), ("ok", 1)):
            with self.subTest(status=status):
                text = (f"{ORDINARY_HEADER}\ntest a ... ok\ntest result: {status}. 1 passed; {failed} failed; 0 ignored; "
                        "0 measured; 0 filtered out; finished in 0.1s\n")
                with self.assertRaises(select_tests.Refusal) as refused:
                    select_tests.parse_summaries(text)
                self.assertEqual(refused.exception.code, select_tests.EXECUTION_MISMATCH)
                self.assertIn("summary status disagrees with its failed count", str(refused.exception))

    def test_nocapture_outcomes_count_each_case_once_with_its_last_outcome_before_the_next_boundary(self):
        """libtest under --nocapture names a case before it runs and prints its outcome alone afterwards."""
        result = "test result: FAILED. 3 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.1s"
        text = "\n".join([
            ORDINARY_HEADER,
            "test a ... first report", "second report", "ok",
            "test b ... ", "a bare start, the report on its own line", "ok",
            "test c ... prints ok", "ok", "then panics", "FAILED",
            "test d ... never finished",
            "test e ... ignored, needs hardware",
            "test f ... report", "ok",
            "test g ... cut by the next target",
            "     Running unittests src/main.rs (target/debug/deps/other-0123abcd)",
            "ok",
            result,
        ]) + "\n"
        summaries = select_tests.parse_summaries(text)
        cache = summaries["kestrike"]
        self.assertEqual((cache["ok"], cache["FAILED"], cache["ignored_names"]), (["a", "b", "f"], ["c"], ["e"]))
        self.assertEqual(summaries["other"]["ok"], [], "an outcome alone with no started case counts nothing")
        self.assertEqual(summaries["other"]["lines"], 1)
        suffixed = select_tests.parse_summaries(f"{ORDINARY_HEADER}\ntest h ... report\nignored, a reason\n{result}\n")
        self.assertEqual(suffixed["kestrike"]["ignored_names"], ["h"])
        unsummarized = select_tests.parse_summaries(f"{ORDINARY_HEADER}\ntest i ... report\nok\n")
        self.assertEqual(unsummarized["kestrike"]["ok"], ["i"], "the end of the text commits the last case")

    def test_the_qemu_entry_selects_the_guest_case_among_the_ordinary_ignores(self):
        declared = INVENTORY["qemu"]
        self.assertEqual((declared["crate"], declared["target"]), ("kestrike", "kestrike"))
        self.assertEqual(declared["tests"], ["bind::guest_tests::the_binder_binds_and_releases_the_guest_s_controller"])
        self.assertLessEqual(set(declared["tests"]), set(ORDINARY_IGNORED))
        for edit in (
            lambda inv: inv.pop("qemu"),
            lambda inv: inv["qemu"].update(tests=[]),
            lambda inv: inv["qemu"].update(target="spdk_sys"),
        ):
            inventory = copy.deepcopy(COMMITTED)
            edit(inventory)
            self.assertIsNotNone(select_tests.check_inventory(inventory), edit)
        registry = select_tests.load_registry(select_tests.REGISTRY, COMMITTED["baseline"])
        inventory = copy.deepcopy(COMMITTED)
        inventory["qemu"]["tests"].append(ORDINARY_RUNNABLE[0])
        with self.assertRaises(select_tests.Refusal) as refused:
            select_tests.declare(inventory, registry, CATALOG)
        self.assertIn(f"the qemu entry selects tests its target does not ignore: ['{ORDINARY_RUNNABLE[0]}']", str(refused.exception))

    def test_a_qemu_run_credits_only_the_guest_case_executed_ok_by_exact_id_against_the_host_listing(self):
        code, report = self.qemu()
        self.assertEqual(code, 0, report)
        self.assertEqual(report["cfg"], "qemu")
        counts = report["targets"]["kestrike"]
        self.assertEqual((counts["selected"], counts["runnable"], counts["declared_ignored"]), (1, 1, 0))
        code, report = self.qemu(output=self.qemu_output())
        self.assertEqual(code, 0, report)
        counts = report["targets"]["kestrike"]
        self.assertEqual((counts["executed"], counts["observed_ignored"], counts["filtered"]),
                         (1, 0, len(ORDINARY_RUNNABLE) + len(ORDINARY_IGNORED) - 1))
        listed = len(ORDINARY_RUNNABLE) + len(ORDINARY_IGNORED)
        for name, output, exit_code, reason in (
            ("a stale guest executable", self.qemu_output(filtered=listed - 3), 0, f"filtered out {listed - 3} tests, expected {listed - 1}"),
            ("no execution", self.qemu_output(ran=[], filtered=listed), 0, "executed 0 of 1 runnable tests"),
            ("a failed case", self.qemu_output(failed=INVENTORY["qemu"]["tests"]), 101, "failed 1 tests"),
            ("a cut console", f"{self.GUEST_HEADER}\nguest-binder: ready\nrunning 1 test\n", 124, "produced no summary"),
            ("a case that never finished", self.qemu_output().replace("released\nok\n", "released\n"), 0,
             "kestrike reports 0 executed outcomes for a summary of 1"),
            ("a case that never finished, with the letters of the word in a report of its own",
             self.qemu_output().replace("released\nok\n", "released\nguest-binder: lookup done\n"), 0,
             "kestrike reports 0 executed outcomes for a summary of 1"),
            ("a case that never finished, with the letters of the word on the line of its name",
             self.qemu_output().replace("default refused", "lookup refused").replace("released\nok\n", "released\n"), 0,
             "kestrike reports 0 executed outcomes for a summary of 1"),
            ("a case that never finished, with the letters of the word in a line of the kernel",
             self.qemu_output().replace("released\nok\n", "released\n[    4.1] nvme nvme0: token released\n"), 0,
             "kestrike reports 0 executed outcomes for a summary of 1"),
            ("a nonzero exit", self.qemu_output(), 6, "the run exited 6"),
        ):
            with self.subTest(case=name):
                code, report = self.qemu(output=output, exit_code=exit_code)
                self.assertEqual(code, 4, report)
                self.assertFalse(report["credited"], report)
                self.assertIn(reason, report["reason"])
        code, report = self.qemu(names=WORKER_CASES, ignored=[], header=WORKER_HEADER)
        self.assertEqual(code, 1, report)
        self.assertIn("the qemu listing spans targets ['sim_worker'], declared kestrike", report["reason"])

    def blocked(self, lane, **kwargs):
        """The run's code, report and the blocked reasons of each row, keyed by row id."""
        code, report = self.qualified(lane, output=self.qualified_output(lane, **kwargs))
        return code, report, {row["id"]: row["reasons"] for row in report["rows"] if not row["credited"]}

    def blocked_in_row(self, lane, row_id, others, lines):
        """`blocked` over `others` and `lines`, with each of `lines` printed by a case of row `row_id`, as that row's
        tests print every line its judge reads, a line that none of the row's patterns matches included."""
        own = ROW_LINES[row_id] + [line for line in lines if line not in ROW_LINES[row_id]]
        with unittest.mock.patch.dict(ROW_LINES, {row_id: own}):
            return self.blocked(lane, lines=others + lines)

    def test_every_qualified_test_row_has_exactly_one_witness_fixture(self):
        rows = {
            row["id"] for lane in INVENTORY["qualified"].values() if "target" in lane
            for row in lane["rows"]
        }
        self.assertSetEqual(rows, set(ROW_LINES))

    def test_every_qualified_test_lane_credits_its_rows_executed_ok_by_exact_id(self):
        self.assertEqual(sorted(QUALIFIED_HEADERS), ["campaigns", "isa-aarch64", "isa-x86-64", "long-run", "search", "search-nightly"])
        for lane, declared in INVENTORY["qualified"].items():
            if "target" not in declared:
                continue
            with self.subTest(lane=lane):
                code, report = self.qualified(lane)
                self.assertEqual(code, 0, report)
                self.assertEqual((report["cfg"], report["module"]), ("qualified", lane))
                selection = select_tests.selection_of(declared)
                counts = report["targets"][declared["target"]]
                self.assertEqual((counts["selected"], counts["runnable"], counts["declared_ignored"]), (len(selection), len(selection), 0))
                code, report = self.qualified(lane, output=self.qualified_output(lane))
                self.assertEqual(code, 0, report)
                counts = report["targets"][declared["target"]]
                self.assertEqual((counts["executed"], counts["observed_ignored"], counts["filtered"]),
                                 (len(selection), 0, len(QUALIFIED_LISTED[lane]) - len(selection)))
                self.assertEqual([(row["id"], row["credited"]) for row in report["rows"]],
                                 [(row["id"], True) for row in declared["rows"]])

    def test_the_qualified_schema_refuses_each_malformed_row_and_lane(self):
        self.assertIsNone(select_tests.check_inventory(COMMITTED))
        long_run = INVENTORY["qualified"]["long-run"]
        self.assertEqual(long_run["rows"][0]["tests"], ["long_run::the_long_run_gate_passes"])
        self.assertLessEqual(set(select_tests.selection_of(long_run)), set(WORKER_IGNORED))
        q = "qualified"
        edits = {
            "no qualified map": lambda inv: inv.pop(q),
            "a repeated row id": lambda inv: inv[q]["search"]["rows"][0].update(id="frame-fuzz"),
            "a duplicate selection": lambda inv: inv[q]["long-run"]["rows"][1]["tests"].append("long_run::the_long_run_gate_passes"),
            "a test in two rows": lambda inv: inv[q]["long-run"]["rows"][1].update(
                tests=["long_run::the_long_run_gate_passes"]),
            "an empty tests list": lambda inv: inv[q]["search"]["rows"][0].update(tests=[]),
            "zero executions": lambda inv: inv[q]["fuzz-smoke"]["rows"][0].update(executions=0),
            "a fuzz row without executions": lambda inv: inv[q]["fuzz"]["rows"][1].pop("executions"),
            "a boolean execution count": lambda inv: inv[q]["fuzz"]["rows"][0].update(executions=True),
            "a search without its bound": lambda inv: inv[q]["search"]["rows"][0].pop("bound"),
            "a malformed bound": lambda inv: inv[q]["search"]["rows"][0].update(bound="("),
            "a malformed witness": lambda inv: inv[q]["search"]["rows"][0].update(witnesses=["("]),
            "a row with no witness or member": lambda inv: inv[q]["search"]["rows"][0].update(witnesses=[]),
            "a cohort without members": lambda inv: inv[q]["campaigns"]["rows"][1].pop("members"),
            "a member expression without a group": lambda inv: inv[q]["campaigns"]["rows"][1].update(member="^cohort: "),
            "a repeated member": lambda inv: inv[q]["long-run"]["rows"][2]["members"].append("units=65 slots=33 chunk=4096 reserve=2"),
            "zero seeds": lambda inv: inv[q]["long-run"]["rows"][1].update(seeds=0),
            "another kind": lambda inv: inv[q]["search"]["rows"][0].update(kind="fuzz"),
            "another tier": lambda inv: inv[q]["search"].update(tier="weekly"),
            "an empty lane": lambda inv: inv[q]["search"].update(rows=[]),
            "a lane outside its crate": lambda inv: inv[q]["search"].update(crate="spdk-sys"),
            "a fuzz row without seconds": lambda inv: inv[q]["fuzz-smoke"]["rows"][0].update(seconds=0),
            "a fuzz target twice": lambda inv: inv[q]["fuzz-smoke"]["rows"][1].update(target="frame"),
            "an unknown fuzz target": lambda inv: inv[q]["fuzz-smoke"]["rows"][0].update(target="header"),
            "a missing fuzz target": lambda inv: inv[q]["fuzz"]["rows"].pop(),
            "a member expression with two groups": lambda inv: inv[q]["campaigns"]["rows"][1].update(member="^(a)(b)$"),
            "an isa lane without its arch": lambda inv: inv[q]["isa-x86-64"].pop("arch"),
            "an isa lane of another arch": lambda inv: inv[q]["isa-aarch64"].update(arch="riscv64"),
            "an isa lane without features": lambda inv: inv[q]["isa-x86-64"].update(features=[]),
            "an isa lane naming a feature twice": lambda inv: inv[q]["isa-aarch64"]["features"].append("sha2"),
            "an isa lane with a search row": lambda inv: inv[q]["isa-x86-64"]["rows"][0].update(kind="search", bound="^x$"),
            "an isa row in a search lane": lambda inv: inv[q]["search"]["rows"][0].update(kind="isa"),
            "a fleet-scenarios row without members or tables": lambda inv: [
                fleet_row(inv, "fleet-scenarios").pop(key) for key in ("member", "members", "judged", "hostile")],
            "a fleet-scenarios row without members": lambda inv: [
                fleet_row(inv, "fleet-scenarios").pop(key) for key in ("member", "members")],
            "a fleet-scenarios row without its judged table": lambda inv: fleet_row(inv, "fleet-scenarios").pop("judged"),
            "a fleet-scenarios row without its hostile table": lambda inv: fleet_row(inv, "fleet-scenarios").pop("hostile"),
            "a judged scenario that no member names": lambda inv: fleet_row(inv, "fleet-scenarios")["judged"][0]["scenarios"].append(
                "restarts-wide"),
            "a hostile scenario that no member names": lambda inv: fleet_row(inv, "fleet-scenarios")["hostile"].update(
                {"foreign-wide": {"profile": "hostile:store-kill", "verdicts": ["volume kept"],
                                  "credit": "unrun [a hostile profile earns no credit]", "situations": 1}}),
            "a member scenario in neither table": lambda inv: fleet_row(inv, "fleet-scenarios")["hostile"].pop("foreign"),
            "a hostile entry without its situation count": lambda inv: fleet_row(inv, "fleet-scenarios")["hostile"]["foreign"].pop(
                "situations"),
            "a hostile entry with a boolean situation count": lambda inv: fleet_row(inv, "fleet-scenarios")["hostile"]["foreign"].update(
                situations=True),
            # A table's verdict list names one verdict or more, each as a run line prints it: lower-case words with one
            # blank between them. A name of blanks would bind a line's verdict of blanks.
            "a hostile entry with no verdict": lambda inv: fleet_row(inv, "fleet-scenarios")["hostile"]["foreign"].update(verdicts=[]),
            "a hostile entry with an empty verdict name": lambda inv: fleet_row(inv, "fleet-scenarios")["hostile"]["foreign"].update(
                verdicts=[""]),
            "a hostile entry with a blank verdict name": lambda inv: fleet_row(inv, "fleet-scenarios")["hostile"]["foreign"].update(
                verdicts=[" "]),
            "a hostile entry with a verdict name that ends in a blank": lambda inv: fleet_row(inv, "fleet-scenarios")["hostile"][
                "foreign"]["verdicts"].append("fence "),
            "a judged group with no verdict": lambda inv: fleet_row(inv, "fleet-scenarios")["judged"][0].update(verdicts=[]),
            "a judged group with a blank verdict name": lambda inv: fleet_row(inv, "fleet-scenarios")["judged"][0].update(
                verdicts=[" "]),
            "a judged group with a boolean situation count": lambda inv: fleet_row(inv, "fleet-scenarios")["judged"][0].update(
                situations=False),
            "a fleet-cycles row without members": lambda inv: [
                fleet_row(inv, "fleet-cycles").pop(key) for key in ("member", "members")],
        }
        for name, edit in edits.items():
            with self.subTest(edit=name):
                inventory = copy.deepcopy(COMMITTED)
                edit(inventory)
                self.assertIsNotNone(select_tests.check_inventory(inventory), name)
        # declare() reads the registry to refuse a lane selection on the wrong side of its target's ignores.
        registry = select_tests.load_registry(select_tests.REGISTRY, COMMITTED["baseline"])
        for name, edit, wrong in (
            ("an ignored test in a runnable lane", lambda inv: inv[q]["search"]["rows"][0].update(
                tests=["net::serve_search_tests::the_nightly_search_exhausts_its_bound"]),
             "net::serve_search_tests::the_nightly_search_exhausts_its_bound"),
            ("a runnable test in an ignored lane", lambda inv: inv[q]["long-run"]["rows"][0].update(
                tests=["worker::cases_run_on_one_thread"]), "worker::cases_run_on_one_thread"),
        ):
            with self.subTest(edit=name):
                inventory = copy.deepcopy(COMMITTED)
                edit(inventory)
                self.assertIsNone(select_tests.check_inventory(inventory), name)
                with self.assertRaises(select_tests.Refusal) as refused:
                    select_tests.declare(inventory, registry, CATALOG)
                self.assertEqual(refused.exception.code, 1)
                self.assertIn(f"selects tests on the wrong side of its target's ignores: ['{wrong}']", str(refused.exception))

    ASAN_SPDK_HEADER = "     Running unittests src/lib.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/spdk_sys-b25a6d8b23b3044e)"
    ASAN_CACHE_HEADER = "     Running unittests src/lib.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/kestrike-9182b89a273caa7d)"
    ASAN_NET_HEADER = "     Running src/net_unit.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/net_unit-64f1c9a2e07b35d8)"
    ASAN_FAILOVER_HEADER = "     Running src/failover_unit.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/failover_unit-3c5d7e9f1a2b4c6d)"
    # A runnable test of `net_unit` in the sanitized build: one of the module the asan entry requires of that target.
    ASAN_NET = ["net::put_tests::a_sanitized_witness"]
    # A runnable test of `failover_unit` in the sanitized build, of the module the asan entry requires of that target.
    ASAN_FAILOVER = ["failover::route_tests::a_sanitized_witness"]

    def asan(self, controls=None, witnesses=None, ignored=None, output=None, exit_code=0, net=None, failover=None):
        """Judge the sanitized lane's listings of its four targets: the spdk-sys shim `controls` (every required one
        by default), the kestrike `witnesses` (one per required module and every required test by default)
        beside the lane's ignores, the runnable tests `net` of `net_unit` (`ASAN_NET` by default) beside that
        target's ignores, and the runnable tests `failover` of `failover_unit` (`ASAN_FAILOVER` by default) beside
        that target's; with `net` or `failover` empty, the listings hold no section of that target."""
        required = INVENTORY["asan"]["required"]
        controls = required["spdk_sys"]["tests"] if controls is None else controls
        witnesses = [*[f"{m}::a_sanitized_witness" for m in required["kestrike"]["modules"]], *required["kestrike"]["tests"]] if witnesses is None else witnesses
        ignored = ASAN_IGNORED if ignored is None else ignored
        net = self.ASAN_NET if net is None else net
        failover = self.ASAN_FAILOVER if failover is None else failover
        spdk = [*controls, "registry_tests::a_registry_probe"]
        cache = [*witnesses, *UNRELATED]
        args = [
            "run" if output is not None else "listing", "--cfg", "asan",
            "--list", self.file("list", listing(spdk, self.ASAN_SPDK_HEADER) + listing(cache + ignored, self.ASAN_CACHE_HEADER)
                                + (listing(net + ASAN_NET_IGNORED, self.ASAN_NET_HEADER) if net else "")
                                + (listing(failover + ASAN_FAILOVER_IGNORED, self.ASAN_FAILOVER_HEADER) if failover else "")),
            "--ignored", self.file("ignored", listing([], self.ASAN_SPDK_HEADER) + listing(ignored, self.ASAN_CACHE_HEADER)
                                   + (listing(ASAN_NET_IGNORED, self.ASAN_NET_HEADER) if net else "")
                                   + (listing(ASAN_FAILOVER_IGNORED, self.ASAN_FAILOVER_HEADER) if failover else "")),
        ]
        if output is not None:
            args += ["--output", self.file("output", output), "--exit", str(exit_code)]
        return self.select(*args), spdk, cache

    def asan_output(self, spdk, cache, ignored=None, failed=(), spdk_filtered=0, net=None, failover=None):
        ignored = ASAN_IGNORED if ignored is None else ignored
        net = self.ASAN_NET if net is None else net
        failover = self.ASAN_FAILOVER if failover is None else failover
        text = f"{self.ASAN_SPDK_HEADER}\n{outcomes(spdk, failed=failed)}{summary(len(spdk) - len(set(spdk) & set(failed)), len(set(spdk) & set(failed)), 0, spdk_filtered)}\n"
        text += f"{self.ASAN_CACHE_HEADER}\n{outcomes(cache, ignored, failed)}{summary(len(cache) - len(set(cache) & set(failed)), len(set(cache) & set(failed)), len(ignored))}\n"
        if net:
            text += f"{self.ASAN_NET_HEADER}\n{outcomes(net, ASAN_NET_IGNORED)}{summary(len(net), 0, len(ASAN_NET_IGNORED))}\n"
        if failover:
            text += (f"{self.ASAN_FAILOVER_HEADER}\n{outcomes(failover, ASAN_FAILOVER_IGNORED)}"
                     f"{summary(len(failover), 0, len(ASAN_FAILOVER_IGNORED))}\n")
        return text

    def test_the_asan_entry_names_the_lanes_four_targets_their_controls_and_the_attributed_modules(self):
        asan = INVENTORY["asan"]
        self.assertEqual(asan["targets"], ["spdk_sys", "kestrike", "net_unit", "failover_unit"])
        self.assertEqual(asan["required"]["kestrike"]["modules"], ["bind", "native", "index"])
        self.assertEqual(asan["required"]["net_unit"], {"modules": ["net"], "tests": []})
        self.assertEqual(asan["required"]["failover_unit"], {"modules": ["failover"], "tests": []})
        self.assertEqual(asan["targets"][1:], COMMITTED["ordinary"]["kestrike"]["unit_tests"],
                         "the sanitized lane runs every unit-test target of Kestrike")
        self.assertEqual(asan["required"]["spdk_sys"]["tests"], [
            "shim_tests::a_one_byte_header_read_is_reported_at_the_shim_frame",
            "shim_tests::the_golden_header_checksums_to_its_published_value",
        ])
        sanitized = [row["id"] for row in REGISTRY["rows"] if row["cfg"] == "asan" and row["target"] == "kestrike"]
        self.assertEqual(asan["ignored"], {"spdk_sys": [], "kestrike": ORDINARY_IGNORED + sanitized, "net_unit": SEARCH_IGNORED,
                                           "failover_unit": []},
                         "the sanitized build ignores what the ordinary and asan registry rows ignore")
        declarations = (ROOT / "crates/kestrike/src/mod.rs").read_text()
        for module in asan["required"]["kestrike"]["modules"]:
            self.assertIn(f"pub mod {module};", declarations)
        shim = (ROOT / "crates/spdk-sys/src/shim_tests.rs").read_text()
        for name in asan["required"]["spdk_sys"]["tests"]:
            self.assertIn(f"fn {name.rsplit('::', 1)[1]}()", shim)

    def test_the_asan_entry_refuses_a_control_the_registry_ignores(self):
        registry = select_tests.load_registry(select_tests.REGISTRY, COMMITTED["baseline"])
        control = COMMITTED["asan"]["required"]["spdk_sys"]["tests"][0]
        rows = dict(registry)
        rows[("ordinary", "spdk_sys", control)] = {"cfg": "ordinary", "target": "spdk_sys", "id": control, "class": "hardware-privileged", "cause": "x"}
        with self.assertRaises(select_tests.Refusal) as refused:
            select_tests.declare(COMMITTED, rows, CATALOG)
        self.assertEqual(refused.exception.code, 1)
        self.assertIn(f"the asan entry requires controls it ignores in spdk_sys: ['{control}']", str(refused.exception))

    def test_an_asan_registry_row_ignores_a_test_only_the_sanitized_build_compiles(self):
        registry = select_tests.load_registry(select_tests.REGISTRY, COMMITTED["baseline"])
        name = "native::chain_tests::real::a_sanitized_only_case"
        row = {"cfg": "asan", "target": "kestrike", "id": name, "class": "hardware-privileged", "cause": "x"}
        rows = {**registry, ("asan", "kestrike", name): row}
        declared = select_tests.declare(COMMITTED, rows, CATALOG)
        self.assertIn(name, declared["asan"]["ignored"]["kestrike"])
        self.assertNotIn(name, declared["ordinary"]["kestrike"]["ignored"]["kestrike"],
                         "the ordinary build compiles no sanitized-only test")
        self.assertEqual(select_tests.judge_registry(rows, select_tests.REGISTRY_ROWS["asan"], None,
                                                     {"kestrike": [name, *ORDINARY_IGNORED]}, date(2026, 10, 19)), [])
        with self.assertRaises(select_tests.Refusal) as refused:
            select_tests.judge_registry(rows, select_tests.REGISTRY_ROWS["qualified"], None, {"kestrike": [name]}, date(2026, 10, 19))
        self.assertIn(f"ignored tests without a registry row ['kestrike: {name}']", str(refused.exception))
        for fault, extra, reason in (
            ("an unsanitized target", {("asan", "sim_worker", name): {**row, "target": "sim_worker"}},
             f"registry row {name} names asan target sim_worker"),
            ("an ordinary ignore", {("asan", "kestrike", ORDINARY_IGNORED[0]): {**row, "id": ORDINARY_IGNORED[0]}},
             f"the asan registry rows repeat ordinary ignores of kestrike: ['{ORDINARY_IGNORED[0]}']"),
        ):
            with self.subTest(fault=fault):
                with self.assertRaises(select_tests.Refusal) as refused:
                    select_tests.declare(COMMITTED, {**registry, **extra}, CATALOG)
                self.assertEqual(refused.exception.code, 1)
                self.assertIn(reason, str(refused.exception))

    def test_every_real_native_chain_case_is_a_hardware_ignore_the_asan_lane_never_requires(self):
        source = (ROOT / "crates/kestrike/src/native/chain_tests/real.rs").read_text()
        cases = re.findall(r'#\[ignore\s*=\s*"[^"]*"\]\s*fn (\w+)\(\) \{\s*run\("(\w+)"\);', source)
        called = re.findall(r'^\s*run\("(\w+)"\);', source, re.MULTILINE)
        self.assertEqual(len(called), 12, "each real case runs one fresh child")
        self.assertEqual([case for case, _ in cases], called, "every real case that initializes the environment is ignored")
        self.assertEqual([case for case, name in cases if case != name], [])
        rows = {row["id"]: row for row in REGISTRY["rows"] if row["cfg"] == "asan" and row["target"] == "kestrike"}
        prefix = "native::chain_tests::real::"
        for case in called:
            with self.subTest(case=case):
                self.assertIn(prefix + case, rows, "the sanitized build declares the case's ignore")
                self.assertEqual(rows[prefix + case]["class"], "hardware-privileged")
                self.assertNotIn(prefix + case, INVENTORY["asan"]["required"]["kestrike"]["tests"])

    def test_an_asan_listing_and_run_are_credited_with_each_modules_attribution(self):
        (code, report), spdk, cache = self.asan()
        self.assertEqual(code, 0, report)
        self.assertEqual(report["cfg"], "asan")
        self.assertEqual(report["targets"]["spdk_sys"]["witnesses"]["controls"], INVENTORY["asan"]["required"]["spdk_sys"]["tests"])
        # UNRELATED holds a bind test beside the module's witness.
        native = 1 + len(INVENTORY["asan"]["required"]["kestrike"]["tests"])
        self.assertEqual(report["targets"]["kestrike"]["witnesses"]["runnable_modules"], {"bind": 2, "native": native, "index": 1})
        self.assertEqual(report["targets"]["kestrike"]["declared_ignored"], len(ASAN_IGNORED))
        self.assertEqual(report["targets"]["net_unit"]["witnesses"]["runnable_modules"], {"net": 1})
        self.assertEqual(report["targets"]["net_unit"]["declared_ignored"], len(ASAN_NET_IGNORED))
        self.assertEqual(report["targets"]["failover_unit"]["witnesses"]["runnable_modules"], {"failover": 1})
        self.assertEqual(report["targets"]["failover_unit"]["declared_ignored"], 0)
        (code, report), _, _ = self.asan(output=self.asan_output(spdk, cache))
        self.assertEqual(code, 0, report)
        self.assertEqual(report["targets"]["kestrike"]["witnesses"]["executed_modules"], {"bind": 2, "native": native, "index": 1})
        self.assertEqual((report["targets"]["net_unit"]["witnesses"]["executed_modules"], report["targets"]["net_unit"]["executed"]),
                         ({"net": 1}, 1))
        self.assertEqual((report["targets"]["failover_unit"]["witnesses"]["executed_modules"], report["targets"]["failover_unit"]["executed"]),
                         ({"failover": 1}, 1))
        self.assertEqual(report["targets"]["spdk_sys"]["witnesses"]["executed_modules"], {"shim_tests": 2})
        self.assertEqual((report["targets"]["spdk_sys"]["executed"], report["targets"]["kestrike"]["executed"]), (len(spdk), len(cache)))

    def test_an_asan_listing_refuses_an_unsanitized_build_a_missing_module_and_a_filtered_run(self):
        required = INVENTORY["asan"]["required"]
        (code, report), _, _ = self.asan(controls=required["spdk_sys"]["tests"][1:])
        self.assertEqual(code, 1, report)
        self.assertIn("spdk_sys omits required controls ['shim_tests::a_one_byte_header_read_is_reported_at_the_shim_frame']", report["reason"])
        (code, report), _, _ = self.asan(witnesses=["bind::a_sanitized_witness", "native::a_sanitized_witness"])
        self.assertEqual(code, 1, report)
        self.assertIn("kestrike lists no runnable test of required modules ['index']", report["reason"])
        (code, report), _, _ = self.asan(ignored=ASAN_IGNORED[1:])
        self.assertEqual(code, 1, report)
        self.assertIn("declares ignores absent from the --ignored listing", report["reason"])
        # A lane that lists the library's target alone leaves the tests of `net_unit` unrun, and so does a listing of
        # `net_unit` whose runnable tests are none of `net`.
        (code, report), _, _ = self.asan(net=[])
        self.assertEqual(code, 1, report)
        self.assertIn("declared targets absent from the --list listing ['net_unit']", report["reason"])
        (code, report), _, _ = self.asan(net=["storage::a_sanitized_witness"])
        self.assertEqual(code, 1, report)
        self.assertIn("net_unit lists no runnable test of required modules ['net']", report["reason"])
        # The same holds of `failover_unit` and the tests of `failover`.
        (code, report), _, _ = self.asan(failover=[])
        self.assertEqual(code, 1, report)
        self.assertIn("declared targets absent from the --list listing ['failover_unit']", report["reason"])
        (code, report), _, _ = self.asan(failover=["storage::a_sanitized_witness"])
        self.assertEqual(code, 1, report)
        self.assertIn("failover_unit lists no runnable test of required modules ['failover']", report["reason"])
        (code, report), spdk, cache = self.asan()
        (code, report), _, _ = self.asan(output=self.asan_output(spdk, cache, net=[]))
        self.assertEqual(code, 4, report)
        self.assertIn("net_unit produced no summary", report["reason"])
        (code, report), _, _ = self.asan(output=self.asan_output(spdk, cache, failover=[]))
        self.assertEqual(code, 4, report)
        self.assertIn("failover_unit produced no summary", report["reason"])
        for name, output, exit_code, reason in (
            ("a filtered run", self.asan_output(spdk, cache, spdk_filtered=1), 0, "spdk_sys filtered out 1 tests"),
            ("a failed control", self.asan_output(spdk, cache, failed=spdk[:1]), 101, "spdk_sys failed 1 tests"),
            ("a cut run", f"{self.ASAN_SPDK_HEADER}\n{outcomes(spdk)}", 143, "spdk_sys produced 0 summaries"),
            ("a nonzero exit", self.asan_output(spdk, cache), 1, "the run exited 1"),
        ):
            with self.subTest(case=name):
                (code, report), _, _ = self.asan(output=output, exit_code=exit_code)
                self.assertEqual(code, 4, report)
                self.assertFalse(report["credited"])
                self.assertIn(reason, report["reason"])

    def test_each_native_chain_judge_id_requires_its_own_completed_asan_result(self):
        required = [name for name in INVENTORY["asan"]["required"]["kestrike"]["tests"] if name.startswith("native::chain_tests::")]
        real = (ROOT / "crates/kestrike/src/native/chain_tests/real.rs").read_text()
        judges = (ROOT / "crates/kestrike/src/native/chain_tests.rs").read_text()
        self.assertEqual(required, [
            "native::chain_tests::real::the_real_case_inventory_is_frozen",
            "native::chain_tests::real::the_native_judge_accepts_exact_boundaries_and_rejects_changed_custody",
            "native::chain_tests::real::the_native_judge_refuses_aggregate_completion_missing_boundaries_and_duplicates",
            "native::chain_tests::the_invalid_contract_judge_requires_a_fatal_asan_report_and_the_free_shim_frame",
        ])
        for name in required:
            source = real if name.startswith("native::chain_tests::real::") else judges
            self.assertIn(f"#[test]\nfn {name.rsplit('::', 1)[1]}()", source)
        _, spdk, cache = self.asan()
        witnesses = [name for name in cache if name not in UNRELATED]
        for name in required:
            with self.subTest(id=name, fault="absent listing"):
                (code, report), _, _ = self.asan(witnesses=[test for test in witnesses if test != name])
                self.assertEqual(code, 1, report)
                self.assertFalse(report["credited"])
                self.assertIn(name, report["reason"])
            with self.subTest(id=name, fault="duplicate listing"):
                (code, report), _, _ = self.asan(witnesses=[*witnesses, name])
                self.assertEqual(code, 1, report)
                self.assertFalse(report["credited"])
            with self.subTest(id=name, fault="ignored listing"):
                (code, report), _, _ = self.asan(witnesses=[test for test in witnesses if test != name], ignored=[*ASAN_IGNORED, name])
                self.assertEqual(code, 1, report)
                self.assertFalse(report["credited"])
                self.assertIn(f"ignored tests without a registry row ['kestrike: {name}']", report["reason"])
            with self.subTest(id=name, fault="failed run"):
                (code, report), _, _ = self.asan(output=self.asan_output(spdk, cache, failed=[name]), exit_code=101)
                self.assertEqual(code, 4, report)
                self.assertFalse(report["credited"])
            with self.subTest(id=name, fault="missing result"):
                (code, report), _, _ = self.asan(output=self.asan_output(spdk, [test for test in cache if test != name]))
                self.assertEqual(code, 4, report)
                self.assertFalse(report["credited"])
            with self.subTest(id=name, fault="duplicate result"):
                (code, report), _, _ = self.asan(output=self.asan_output(spdk, [*cache, name]))
                self.assertEqual(code, 4, report)
                self.assertFalse(report["credited"])
        output = self.asan_output(spdk, cache)
        cache_summary = summary(len(cache), 0, len(ASAN_IGNORED))
        for fault, bad in [("filtered", output.replace(cache_summary, summary(len(cache), 0, len(ASAN_IGNORED), 1))),
                           ("interrupted", output.replace(cache_summary, ""))]:
            with self.subTest(fault=fault):
                (code, report), _, _ = self.asan(output=bad)
                self.assertEqual(code, 4, report)
                self.assertFalse(report["credited"])

    def test_each_test_of_net_unit_that_the_workspace_job_cites_stands_in_its_inventory_entry(self):
        """The listing judge requires the tests that records of the catalog's `workspace` job cite of the library's
        target, which names the job, less those `net_unit`'s entry holds by name. A cited test that builds in
        `net_unit` and is missing from that entry is therefore required of a target that does not list it, and
        the workspace lane fails at its listing on a full build, which no other case of this script makes. The
        tests of `net` build in `net_unit` but those of the modules `net/mod.rs` declares above its `unit_test!`
        and those of a module of `net` that defines its own, as the lane-script case of the roots' macros holds
        them; each cited test among the rest stands in `net_unit`'s entry."""
        source = ROOT / "crates/kestrike/src/net"
        above, macro, _ = (source / "mod.rs").read_text(encoding="utf-8").partition("macro_rules! unit_test {")
        self.assertTrue(macro, "net/mod.rs defines the `unit_test!` of the modules declared below it")
        library = {f"net::{name}::" for name in re.findall(r"(?m)^(?:pub(?:\([^)]*\))? )?mod (\w+);", above)}
        library |= {f"net::{path.stem}::" for path in source.glob("*.rs")
                    if path.name != "mod.rs" and "macro_rules! unit_test {" in path.read_text(encoding="utf-8")}
        self.assertIn("net::client::", library)
        cited = {test for record in CATALOG["records"] if record.get("job") == "workspace" for test in select_tests.cited_tests(record)}
        moved = sorted(test for test in cited if test.startswith("net::") and not test.startswith(tuple(library)))
        declared = COMMITTED["ordinary"]["kestrike"]["required"]["net_unit"]["tests"]
        self.assertGreater(len(moved), 0)
        self.assertEqual([test for test in moved if test not in declared], [],
                         "a test of net_unit that a record of the workspace job cites is missing from net_unit's tests "
                         "in scripts/test-inventory.json")

    # The modules of `failover` that define their own `unit_test!` and so keep their tests in the library's target,
    # each by its file under `crates/kestrike/src/failover` and the path its tests are listed under.
    FAILOVER_LIBRARY = {
        "creation_replay_tests.rs": "failover::reconcile_tests::creation_replay::",
        "detect_route_replay_tests.rs": "failover::detect_route_replay_tests::",
        "loss_replay_tests.rs": "failover::reconcile_tests::loss_replay::",
        "planned/request_tests.rs": "failover::planned::request::tests::",
        "report/sha256_tests.rs": "failover::report::sha256_tests::",
        "standbys_replay_tests.rs": "failover::reconcile_tests::standbys_replay::",
        "tenure_replay_tests.rs": "failover::tenure_replay_tests::",
    }

    def test_each_test_of_failover_unit_that_the_workspace_job_cites_stands_in_its_inventory_entry(self):
        """The listing judge requires the tests that records of the catalog's `workspace` job cite of the library's
        target, less those another target's entry holds by name, and it requires each test an entry holds of that
        entry's target. The tests of `failover` build in `failover_unit` but those of a module that defines its own
        `unit_test!`, which `FAILOVER_LIBRARY` names: `failover/mod.rs` defines the module's `unit_test!` ahead of
        its first `mod` line, so no module stays by standing above it. Each cited test among the moved ones stands
        in `failover_unit`'s entry, and the entry holds no test of a module that stays, which the judge would
        require of a target that does not list it, and no test that no record cites: the crate's anchors are read
        from the entries of the library's target and of `net_unit` alone. The modules that stay are the ones a lane runs in the library's
        target by name: each test of `failover` that the registry ignores in `kestrike`, a Quint replay, and
        each that a qualified lane of that target names lies in one of them, and each of them holds such a test."""
        source = ROOT / "crates/kestrike/src/failover"
        above, macro, below = (source / "mod.rs").read_text(encoding="utf-8").partition("macro_rules! unit_test {")
        self.assertTrue(macro, "failover/mod.rs defines the `unit_test!` of the modules declared below it")
        self.assertTrue(below.startswith("\n    ($($test:tt)*) => { $crate::failover_unit_test! { $($test)* } };\n}\n"),
                        "the `unit_test!` of failover/mod.rs hands its tests to `failover_unit_test!`")
        self.assertEqual(re.findall(r"(?m)^(?:pub(?:\([^)]*\))? )?mod \w+;", above), [],
                         "failover/mod.rs declares no module above its `unit_test!`")
        own = sorted(str(path.relative_to(source)) for path in source.rglob("*.rs")
                     if path != source / "mod.rs" and "macro_rules! unit_test {" in path.read_text(encoding="utf-8"))
        self.assertEqual(own, sorted(self.FAILOVER_LIBRARY), "the modules of failover that define their own `unit_test!`")
        library = tuple(self.FAILOVER_LIBRARY.values())
        named = {row["id"] for row in REGISTRY["rows"] if row["cfg"] == "ordinary" and row["target"] == "kestrike"}
        named |= {test for lane in COMMITTED["qualified"].values() if lane.get("target") == "kestrike"
                  for row in lane["rows"] for test in row["tests"]}
        named = sorted(test for test in named if test.startswith("failover::"))
        self.assertEqual([test for test in named if not test.startswith(library)], [],
                         "a test of failover that a lane runs in the library's target by name builds in failover_unit")
        self.assertEqual([prefix for prefix in library if not any(test.startswith(prefix) for test in named)], [],
                         "a module of failover keeps its tests in the library's target and no lane names one there")
        cited = {test for record in CATALOG["records"] if record.get("job") == "workspace" for test in select_tests.cited_tests(record)}
        moved = sorted(test for test in cited if test.startswith("failover::") and not test.startswith(library))
        declared = COMMITTED["ordinary"]["kestrike"]["required"]["failover_unit"]["tests"]
        self.assertGreater(len(moved), 0)
        self.assertEqual([test for test in moved if test not in declared], [],
                         "a test of failover_unit that a record of the workspace job cites is missing from failover_unit's "
                         "tests in scripts/test-inventory.json")
        self.assertEqual([test for test in declared if not test.startswith("failover::") or test.startswith(library)], [],
                         "failover_unit's tests in scripts/test-inventory.json name a test the target does not build")
        self.assertEqual([test for test in declared if test not in cited], [],
                         "failover_unit's tests in scripts/test-inventory.json hold a test no record of the workspace job "
                         "cites: `anchors` of crates/kestrike/src/net/terminal_tests.rs reads no anchor of this entry")

    def test_each_stored_plant_names_the_test_target_that_builds_its_proof(self):
        """`scripts/plant-runner.py` reruns a plant's proof by name in the test target its record names as `target`,
        and in the library's where the record names none; the helper rejects a name its target does not list, and
        the plant then has no verdict. A test of `failover` builds in `failover_unit` unless its module defines its
        own `unit_test!` (`FAILOVER_LIBRARY`), and a test of `net` in `net_unit` unless `net/mod.rs` declares its
        module above its `unit_test!` or the module defines its own. Each stored plant's record therefore names the
        target its proof builds in by those rules, and a proof of the library's target names none. The store holds
        a proof of each kind: of a module of `net` that stays, of `failover_unit`, and of a module outside both."""
        net = ROOT / "crates/kestrike/src/net"
        above, macro, _ = (net / "mod.rs").read_text(encoding="utf-8").partition("macro_rules! unit_test {")
        self.assertTrue(macro, "net/mod.rs defines the `unit_test!` of the modules declared below it")
        stays = {f"net::{name}::" for name in re.findall(r"(?m)^(?:pub(?:\([^)]*\))? )?mod (\w+);", above)}
        stays |= {f"net::{path.stem}::" for path in net.glob("*.rs")
                  if path.name != "mod.rs" and "macro_rules! unit_test {" in path.read_text(encoding="utf-8")}
        stays |= set(self.FAILOVER_LIBRARY.values())

        def builds_in(proof):
            if proof.startswith(tuple(stays)):
                return None
            return {"net": "net_unit", "failover": "failover_unit"}.get(proof.split("::", 1)[0])

        self.assertEqual((builds_in("net::put_tests::a_case"), builds_in("net::client::tests::a_case"),
                          builds_in("failover::route_tests::a_case"), builds_in("failover::report::sha256_tests::a_case"),
                          builds_in("storage::hit_tests::a_case")), ("net_unit", None, "failover_unit", None, None))
        records = sorted((ROOT / "verification/plants").glob("*/plant.json"))
        plants = {path.parent.name: json.loads(path.read_text(encoding="utf-8")) for path in records}
        self.assertGreater(len(plants), 0)
        self.assertEqual({name: plant.get("target") for name, plant in plants.items()},
                         {name: builds_in(plant["proof"]) for name, plant in plants.items()},
                         "a plant's record names another test target than the one that builds its proof")
        kinds = {builds_in(plant["proof"]) for plant in plants.values()}
        self.assertEqual(kinds, {None, "failover_unit"}, "the store's proofs build in these targets")
        self.assertTrue(any(plant["proof"].startswith("net::") for plant in plants.values()))

    def test_each_stored_plant_s_patch_applies_to_this_tree(self):
        """A plant is a patch against the head, and `scripts/plant-runner.py` settles a plant whose patch Git
        refuses as `does not apply`, with no rerun of its proof and no sweep: a change to a planted file that moves
        the patch's lines takes the plant out of every score without a failure anywhere. Each stored patch
        therefore passes `git apply --check` on this checkout's tree, so the change that moves a planted line
        carries the plant's patch with it."""
        patches = sorted((ROOT / "verification/plants").glob("*/plant.patch"))
        self.assertGreater(len(patches), 0)
        refused = {}
        for patch in patches:
            check = subprocess.run(["git", "apply", "--check", str(patch.relative_to(ROOT))], cwd=ROOT,
                                   capture_output=True, text=True, check=False)
            if check.returncode != 0:
                refused[patch.parent.name] = check.stderr.strip()
        self.assertEqual(refused, {}, "a stored plant's patch does not apply to this tree")

    def test_a_unit_test_listed_by_two_targets_of_one_module_tree_is_refused(self):
        """Kestrike's unit tests build in the library's target, in `net_unit` and in `failover_unit` from one
        module tree, each test in one of the three, and the inventory names the three as the crate's `unit_tests`. A
        listing in which two hold one name comes from a build that compiled the test into both, as a test whose
        attribute goes around the tree's `#[test]` is compiled, and the judge refuses it under the test's name and
        both targets, in the ordinary cfg and in the sanitized lane's. The same name in a target outside `unit_tests` is another test and
        is not refused for it. A `unit_tests` list of one target, or with a target the crate does not declare, is a
        malformed inventory."""
        self.assertEqual(COMMITTED["ordinary"]["kestrike"]["unit_tests"], ["kestrike", "net_unit", "failover_unit"])
        shared = "net::put_tests::a_test_that_both_targets_compiled"
        targets = {"kestrike": [*ORDINARY_RUNNABLE, shared], "net_unit": ["net::put_tests::a_case", shared],
                   "failover_unit": ["failover::route_tests::a_case"]}
        with self.assertRaises(select_tests.Refusal) as refused:
            select_tests.check_one_target(INVENTORY, ["kestrike"], targets, {})
        self.assertEqual(refused.exception.code, 1)
        self.assertIn(f"1 unit tests of kestrike are listed by more than one target, {shared} by ['kestrike', 'net_unit']: "
                      "a unit test builds in one target", str(refused.exception))
        select_tests.check_one_target(INVENTORY, ["kestrike"], {**targets, "net_unit": ["net::put_tests::a_case"]}, {})
        select_tests.check_one_target(INVENTORY, ["kestrike"], {"kestrike": [shared], "sim_worker": [shared], "bind_cli": [shared]}, {})
        (code, report), _, _ = self.asan(net=[*self.ASAN_NET, "native::a_sanitized_witness"])
        self.assertEqual(code, 1, report)
        self.assertIn("1 unit tests of kestrike are listed by more than one target, native::a_sanitized_witness by "
                      "['kestrike', 'net_unit']", report["reason"])
        # The rule holds of each pair of the three targets: a name of `failover_unit` beside the library's, and beside
        # `net_unit`'s.
        for other in ("kestrike", "net_unit"):
            with self.subTest(pair=other), self.assertRaises(select_tests.Refusal) as refused:
                listed = {**targets, "net_unit": ["net::put_tests::a_case"]}
                select_tests.check_one_target(INVENTORY, ["kestrike"],
                                              {**listed, other: [*listed[other], "failover::route_tests::a_case"]}, {})
            self.assertIn(f"1 unit tests of kestrike are listed by more than one target, failover::route_tests::a_case by "
                          f"['{other}', 'failover_unit']: a unit test builds in one target", str(refused.exception))
        (code, report), _, _ = self.asan(failover=[*self.ASAN_FAILOVER, "native::a_sanitized_witness"])
        self.assertEqual(code, 1, report)
        self.assertIn("1 unit tests of kestrike are listed by more than one target, native::a_sanitized_witness by "
                      "['kestrike', 'failover_unit']", report["reason"])
        for name, unit_tests in (("one target", ["kestrike"]), ("an undeclared target", ["kestrike", "another_target"]),
                                 ("a repeated target", ["kestrike", "kestrike"]), ("no list", "kestrike")):
            with self.subTest(name):
                inventory = copy.deepcopy(COMMITTED)
                inventory["ordinary"]["kestrike"]["unit_tests"] = unit_tests
                self.assertEqual(select_tests.check_inventory(inventory),
                                 "crate kestrike needs two or more of its targets as the unit_tests that share its module tree")

    def test_the_qualified_cfg_refuses_a_fuzz_or_unknown_lane(self):
        for lane in ("fuzz-smoke", "absent"):
            with self.subTest(lane=lane):
                code, report = self.select("listing", "--cfg", "qualified", "--module", lane,
                                           "--list", self.file("l", listing(["a"], ORDINARY_HEADER)),
                                           "--ignored", self.file("i", listing([], ORDINARY_HEADER)))
                self.assertEqual(code, 2, report)
                self.assertIn("needs --module naming a test lane", report["reason"])

    def test_a_qualified_lane_refuses_zero_selection_another_target_and_a_mismatched_ignore(self):
        code, report = self.qualified("long-run", names=[], ignored=[])
        self.assertEqual(code, 3, report)
        code, report = self.qualified("long-run", names=WORKER_CASES, ignored=[], header=ORDINARY_HEADER)
        self.assertEqual(code, 1, report)
        self.assertIn("the long-run listing spans targets ['kestrike']", report["reason"])
        code, report = self.qualified("long-run", ignored=[])
        self.assertEqual(code, 1, report)
        self.assertIn("declares ignores absent from the --ignored listing", report["reason"])
        code, report = self.qualified("long-run", ignored=WORKER_IGNORED + WORKER_CASES[:1])
        self.assertEqual(code, 1, report)
        self.assertIn("ignored tests without a registry row", report["reason"])
        missing = QUALIFIED_LISTED["campaigns"][1:]
        code, report = self.qualified("campaigns", names=missing)
        self.assertEqual(code, 1, report)
        self.assertIn(f"lists no runnable tests ['{QUALIFIED_LISTED['campaigns'][0]}']", report["reason"])

    def test_a_qualified_run_refuses_no_execution_a_failure_a_cut_run_and_a_nonzero_exit(self):
        gate = select_tests.selection_of(INVENTORY["qualified"]["long-run"])
        listed = len(QUALIFIED_LISTED["long-run"])
        cases = [
            ("no execution", self.qualified_output("long-run", ran=[], filtered=listed), 0, f"executed 0 of {len(gate)} runnable tests"),
            ("a failure", self.qualified_output("long-run", failed=gate[:1]), 101, "failed 1 tests"),
            ("another case run", self.qualified_output("long-run", ran=gate[1:] + WORKER_CASES[:1]), 0, "executed tests outside the listing"),
            ("an unfiltered run", self.qualified_output("long-run", filtered=0), 0, f"filtered out 0 tests, expected {listed - len(gate)}"),
            ("a missing summary", f"{WORKER_HEADER}\n\nrunning 3 tests\nlong-run: churn: seed 10\n", 0, "produced no summary"),
            ("a timeout marker", self.qualified_output("long-run", tail="##[error]The operation was canceled.\n"), 0, "cancel or timeout marker"),
            ("a nonzero exit", self.qualified_output("long-run"), 124, "the run exited 124"),
        ]
        for name, output, exit_code, reason in cases:
            with self.subTest(case=name):
                code, report = self.qualified("long-run", output=output, exit_code=exit_code)
                self.assertEqual(code, 4, report)
                self.assertFalse(report["credited"], report)
                self.assertIn(reason, report["reason"])

    def test_a_capped_or_interrupted_search_blocks_its_row(self):
        capped = ROW_LINES["serve-search-shallow"][0].replace(": Exhaustive ", ": Incomplete ")
        code, report, blocked = self.blocked("search", lines=[capped])
        self.assertEqual(code, 4, report)
        self.assertEqual(list(blocked), ["serve-search-shallow"])
        self.assertIn("bound incomplete: 0 lines match", blocked["serve-search-shallow"][0])
        self.assertIn("blocked rows: serve-search-shallow: bound incomplete", report["reason"])
        shallower = ROW_LINES["serve-search-shallow"][0].replace("depth: 5 }", "depth: 4 }")
        code, report, blocked = self.blocked("search", lines=[shallower])
        self.assertEqual((code, list(blocked)), (4, ["serve-search-shallow"]), report)
        code, report, blocked = self.blocked("search", tail="##[error]The operation was canceled.\n")
        self.assertEqual(code, 4, report)
        self.assertIn("cancel or timeout marker", blocked["serve-search-shallow"][0])
        code, report = self.qualified("search", output=self.qualified_output("search"), exit_code=143)
        self.assertEqual(code, 4, report)
        self.assertIn("the run exited 143", report["reason"])
        others = [line for row in INVENTORY["qualified"]["long-run"]["rows"] if row["id"] != "deeper-suffix-trees" for line in ROW_LINES[row["id"]]]
        deeper = ROW_LINES["deeper-suffix-trees"]
        code, report, blocked = self.blocked("long-run", lines=others + deeper[:-1])
        self.assertEqual((code, list(blocked)), (4, ["deeper-suffix-trees"]), report)
        self.assertIn("bound incomplete: 0 lines match", blocked["deeper-suffix-trees"][0])
        code, report, blocked = self.blocked("long-run", lines=others + [deeper[0], deeper[1].replace("leaf 7", "leaf 6"), deeper[2]])
        deeper_row = next(row for row in INVENTORY["qualified"]["long-run"]["rows"] if row["id"] == "deeper-suffix-trees")
        self.assertEqual(blocked, {"deeper-suffix-trees": [f"missing witness {deeper_row['witnesses'][1]!r}"]})

    def test_an_edited_warm_cycle_line_blocks_only_its_row(self):
        rows = INVENTORY["qualified"]["long-run"]["rows"]
        others = [line for row in rows if row["id"] != "warm-cycles" for line in ROW_LINES[row["id"]]]
        cycles = ROW_LINES["warm-cycles"]
        census = next(line for line in cycles if line.startswith("cycles: census: "))
        composed = next(line for line in cycles if line.startswith("cycles: composed: "))
        unscored = next(line for line in cycles if line.startswith("cycles: unscored: "))
        for name, before, after in (
            ("a gap filled", census, census.replace("covered 4 gap 4", "covered 5 gap 3")),
            ("a recovery kind unreached", composed, composed.replace(" stale 36 ", " stale 0 ")),
            ("a fresh host missed", composed, composed.replace(" fresh-hosts 16 ", " fresh-hosts 15 ")),
            ("an unscored case dropped", unscored, unscored.replace("; a second fresh host", "")),
            ("a failed verdict", cycles[0], cycles[0].replace("retention pass", "retention FAIL [a rule] at the history")),
            ("a publish-aligned pass", cycles[0], cycles[0].replace("publish-aligned conservation inconclusive "
                                                                   "[no checkpoint or frontier publication follows a quiescent boundary]",
                                                                   "publish-aligned conservation pass")),
        ):
            with self.subTest(edit=name):
                self.assertNotEqual(before, after)
                edited = [after if line == before else line for line in cycles]
                code, report, blocked = self.blocked("long-run", lines=others + edited)
                self.assertEqual((code, list(blocked)), (4, ["warm-cycles"]), report)

    def test_an_edited_publishing_cycle_line_blocks_only_its_row(self):
        rows = INVENTORY["qualified"]["long-run"]["rows"]
        others = [line for row in rows if row["id"] != "publishing-cycles" for line in ROW_LINES[row["id"]]]
        cycles = ROW_LINES["publishing-cycles"]
        seed = cycles[0]
        summary = next(line for line in cycles if line.startswith("publishing: 16 seeds "))
        for name, before, after in (
            ("no publication", seed, re.sub(r"; publications [0-9]+;", "; publications 0;", seed)),
            ("a short check count", seed, seed.replace("; checks 96;", "; checks 95;")),
            ("no suffix load", seed, re.sub(r"; suffix loads [0-9]+;", "; suffix loads 0;", seed)),
            ("a short identity", seed, re.sub(r"identity ([0-9a-f]{15})[0-9a-f]$", r"identity \1", seed)),
            ("a short summary check count", summary, summary.replace("checks 1536", "checks 1535")),
            ("another restart count", summary, summary.replace("of 8 restarts", "of 7 restarts")),
        ):
            with self.subTest(edit=name):
                self.assertNotEqual(before, after)
                edited = [after if line == before else line for line in cycles]
                code, report, blocked = self.blocked("long-run", lines=others + edited)
                self.assertEqual((code, list(blocked)), (4, ["publishing-cycles"]), report)

    def test_a_fleet_settle_count_past_the_bound_blocks_only_its_row(self):
        rows = INVENTORY["qualified"]["long-run"]["rows"]
        others = [line for row in rows if row["id"] != "fleet-roots" for line in ROW_LINES[row["id"]]]
        fleet = ROW_LINES["fleet-roots"]
        closing = "settle at most 19 of 64 rounds"
        self.assertTrue(fleet[-1].endswith(closing))
        for count, credited in ((0, False), (3, False), (4, True), (64, True), (65, False), (100, False), ("064", False), ("07", False)):
            with self.subTest(count=count):
                edited = fleet[:-1] + [fleet[-1].replace(closing, f"settle at most {count} of 64 rounds")]
                code, report, blocked = self.blocked("long-run", lines=others + edited)
                self.assertEqual((code, list(blocked)), (0, []) if credited else (4, ["fleet-roots"]), report)
        second = fleet + [fleet[-1].replace(closing, "settle at most 65 of 64 rounds")]
        code, report, blocked = self.blocked("long-run", lines=others + second)
        self.assertEqual((code, list(blocked)), (4, ["fleet-roots"]), report)
        self.assertIn("bound incomplete: 2 lines match", blocked["fleet-roots"][0])

    def test_a_missing_scheduled_fleet_check_or_crash_cell_blocks_only_its_row(self):
        rows = INVENTORY["qualified"]["search-nightly"]["rows"]
        others = [line for row in rows if row["id"] != "fleet-scheduled-roots" for line in ROW_LINES[row["id"]]]
        scheduled = ROW_LINES["fleet-scheduled-roots"]
        self.assertEqual(len(scheduled), 337)
        witnesses = next(row for row in rows if row["id"] == "fleet-scheduled-roots")["witnesses"]
        code, report, blocked = self.blocked("search-nightly", lines=others + scheduled)
        self.assertEqual((code, blocked), (0, {}), report)
        for name, lines, reason in (
            ("a skipped check", [line for line in scheduled if " lost-alone root 2" not in line], "skipped members ['volume lost-alone root 2']"),
            ("a skipped cell", [line for line in scheduled if " replace-flip-committed " not in line],
             "skipped members ['volume replace-flip-committed root 1']"),
            ("a repeated cell", scheduled + scheduled[12:13], "repeated members ['volume replace-replacement-acknowledged root 1']"),
            ("another root", scheduled + [scheduled[0].replace("root 2", "root 3")], "unexpected members ['volume no-fault root 3']"),
            ("a short count", [line.replace("21 crash cells", "20 crash cells") for line in scheduled], f"missing witness {witnesses[0]!r}"),
            ("a skipped zone check", [line for line in scheduled if " zone loss-replay " not in line], "skipped members ['zone loss-replay root 1']"),
            ("a skipped repair check", [line for line in scheduled if " census-full " not in line],
             "skipped members ['repair-and-host census-full root 2']"),
            ("a short zone count", [line.replace("zone: 41 checks", "zone: 40 checks") for line in scheduled], f"missing witness {witnesses[1]!r}"),
            ("a skipped enrollment cell", [line for line in scheduled if " fresh-designate-committed " not in line],
             "skipped members ['repair-and-host fresh-designate-committed root 1']"),
            ("a short repair count", [line.replace("host: 90 checks", "host: 89 checks") for line in scheduled],
             f"missing witness {witnesses[2]!r}"),
            ("a skipped declared-hold control", [line for line in scheduled if " declared-three-control " not in line],
             "skipped members ['repair-and-host declared-three-control root 1']"),
            ("a skipped roots-and-replays check", [line for line in scheduled if " roots-and-replays host-loss-replay " not in line],
             "skipped members ['roots-and-replays host-loss-replay root 3']"),
            ("a short roots-and-replays count",
             [line.replace("roots-and-replays: 7 checks", "roots-and-replays: 6 checks") for line in scheduled],
             f"missing witness {witnesses[3]!r}"),
            ("a skipped alarm set", [line for line in scheduled if " alarms-census-full " not in line],
             "skipped members ['alarms-census-full root 1']"),
            ("a skipped alarm control", [line for line in scheduled if " alarms-control-extra-row " not in line],
             "skipped members ['alarms-control-extra-row root 1']"),
            ("a short alarm count", [line.replace("alarms: 123 sets", "alarms: 122 sets") for line in scheduled],
             f"missing witness {witnesses[4]!r}"),
        ):
            with self.subTest(edit=name):
                code, report, blocked = self.blocked("search-nightly", lines=others + lines)
                self.assertEqual((code, blocked), (4, {"fleet-scheduled-roots": [reason]}), report)

    def test_a_missing_fleet_scenario_root_or_situation_blocks_only_its_row(self):
        rows = INVENTORY["qualified"]["long-run"]["rows"]
        others = [line for row in rows if row["id"] != "fleet-scenarios" for line in ROW_LINES[row["id"]]]
        scenarios = ROW_LINES["fleet-scenarios"]
        self.assertEqual(len(scenarios), 1856 + 80 + 3)
        code, report, blocked = self.blocked("long-run", lines=others + scenarios)
        self.assertEqual((code, blocked), (0, {}), report)
        situations = next(line for line in scenarios if line.startswith("fleet: situations reached: "))
        stall = next(line for line in scenarios if " stall root 3 " in line)
        self.assertIn("situations 3 of 3", stall)
        count = next(line for line in scenarios if line.startswith("fleet: scenarios: "))
        reached = sum(int(item.rsplit(" ", 1)[1]) for item in situations.split(": ", 2)[2].split(", "))
        first_root_alone = [line for line in scenarios if " profile hostile:" not in line or " root 1 profile " in line]
        self.assertEqual(len(scenarios) - len(first_root_alone), 75)
        hostile_reach = sum(outcome["situations"] for outcome in FLEET_SCENARIOS_ROW["hostile"].values())
        racing = next(line for line in scenarios if " racing root 9 " in line)
        foreign = next(line for line in scenarios if " foreign root 2 " in line)
        racing_reach = next(group["situations"] for group in FLEET_SCENARIOS_ROW["judged"] if "racing" in group["scenarios"])
        self.assertIn(f"situations {racing_reach} of {racing_reach}", racing)
        regressed = next(line for line in scenarios if " record-regressed root 2 " in line)
        held = FLEET_SCENARIOS_ROW["hostile"]["record-regressed"]["situations"]
        self.assertIn(f"situations {held} of {held}", regressed)
        first = int(situations.split(": ", 2)[2].split(", ")[0].rsplit(" ", 1)[1])
        self.assertGreater(first, held)
        unreached = {regressed: regressed.replace(f"situations {held} of {held}", "situations 0 of 0"),
                     situations: situations.replace(f"attach-deferred {first},", f"attach-deferred {first - held},")}
        self.assertTrue(all(old != new for old, new in unreached.items()))

        unrun, flip = "credit unrun [a hostile profile earns no credit]", f"credit {FLEET_FLIP}"
        self.assertEqual(FLEET_SCENARIOS_ROW["hostile"]["foreign"]["credit"], FLEET_FLIP)
        # The verdicts the table names for the two regressed-read entries; the two restart entries hold the first four,
        # and the foreign registrant's entry holds those four and `settle or blocker`.
        store_kill = ["one owner per tenure", "volume kept", "retained set", "host share", "untouched shards"]
        for name, verdicts in (("page-regressed", store_kill), ("record-regressed", store_kill),
                               ("restart-lost-write", store_kill[:4]), ("restart-stale-current-read", store_kill[:4]),
                               ("foreign", [*store_kill[:3], "settle or blocker", store_kill[3]])):
            self.assertEqual(FLEET_SCENARIOS_ROW["hostile"][name]["verdicts"], verdicts)
        paused = FLEET_JUDGED["zone-paused"]["situations"]

        def edited(at, old, new):
            lines = [line.replace(old, new, 1) if at in line else line for line in scenarios]
            self.assertNotEqual(lines, scenarios)
            return lines

        def cut(line):
            """A run line cut to its scenario and root."""
            return line.split(" profile ")[0] if line.startswith("fleet: scenario ") else line

        # The judge reads the situations line's counts by their sum: a reach moved between two names is credited.
        moved = situations.replace(", veto 16,", ", veto 15,").replace(", withdrawn 16", ", withdrawn 17")
        self.assertEqual(len(moved), len(situations))
        self.assertNotEqual(moved, situations)
        code, report, blocked = self.blocked("long-run", lines=others + [moved if line is situations else line for line in scenarios])
        self.assertEqual((code, blocked), (0, {}), report)
        # The judge reads a run line in time linear in its length: a line of 40000 credits, 360000 characters, is refused
        # at once, where a pattern that tried each credit against the rest of the line would take minutes.
        started = time.monotonic()
        code, report, blocked = self.blocked("long-run", lines=others + scenarios + [
            "fleet: scenario racing root 9 profile legal: " + "; credit " * 40000 + "pass"])
        self.assertEqual((code, list(blocked)), (4, ["fleet-scenarios"]), report)
        self.assertIn("1 scenario lines are outside the run line's form", blocked["fleet-scenarios"])
        self.assertLess(time.monotonic() - started, 30)
        for name, lines, reason in (
            ("a skipped hostile run", [line for line in scenarios if " foreign root 5 " not in line], None),
            ("a renamed hostile scenario", [line.replace(" page-regressed root ", " other-regressed root ") for line in scenarios], None),
            ("an undeclared hostile run", scenarios + [fleet_scenario_line("page-regressed root 2").replace("page-", "other-")], None),
            ("a repeated hostile run", scenarios + [fleet_scenario_line("foreign root 2")], None),
            ("a hostile run that passes", edited(" record-regressed root 9 ", unrun, "credit pass"), None),
            ("a store-kill run that fails a verdict",
             edited(" page-regressed root 2 ", "volume kept pass", "volume kept FAIL [a rule] at 1"), None),
            ("a store-kill run short of a situation", edited(" page-regressed root 2 ", "situations 4 of 4", "situations 3 of 4"), None),
            ("a store-kill run with two credits", edited(" restart-lost-write root 3 ", unrun, f"credit pass; {unrun}"), None),
            ("a foreign run under the hostile credit", edited(" foreign root 2 ", flip, unrun), None),
            # The member expression refuses this line, and so does the judge by itself: a credit that names a failure
            # stands on a verdict the line fails.
            ("a foreign run that keeps its volume", edited(" foreign root 3 ", f"volume kept {FLEET_FLIP}", "volume kept pass"),
             f"foreign root 3 fails no verdict, not by its credit {FLEET_FLIP}"),
            ("a foreign run short of its witness", edited(" foreign root 3 ", "situations 1 of 1", "situations 0 of 1"), None),
            # A foreign run's line is a member only with every verdict but `volume kept` passed.
            ("a foreign run with an unrun verdict",
             edited(" foreign root 4 ", "host share pass", "host share unrun [no recovery charged its share]"), None),
            # The member expression accepts each of the five hostile lines below, so the judge alone refuses it: the
            # line names other verdicts than the row's hostile table holds for its scenario, or fails a verdict at
            # another place than its credit names.
            ("a hostile run with a verdict removed", edited(" page-regressed root 2 ", "volume kept pass; ", ""),
             f"page-regressed root 2 judges {store_kill[:1] + store_kill[2:]}, the row {store_kill}"),
            ("a hostile run with two verdicts swapped",
             edited(" record-regressed root 3 ", "volume kept pass; retained set pass", "retained set pass; volume kept pass"),
             f"record-regressed root 3 judges {[store_kill[0], store_kill[2], store_kill[1], *store_kill[3:]]}, the row {store_kill}"),
            ("a hostile run with a verdict renamed", edited(" restart-lost-write root 4 ", "volume kept pass", "fake pass"),
             f"restart-lost-write root 4 judges {[store_kill[0], 'fake', *store_kill[2:4]]}, the row {store_kill[:4]}"),
            ("a hostile run with a word between a verdict's name and its pass",
             edited(" restart-stale-current-read root 5 ", "volume kept pass", "volume kept fake pass"),
             f"restart-stale-current-read root 5 judges {[store_kill[0], 'volume kept fake', *store_kill[2:4]]}, the row {store_kill[:4]}"),
            ("a foreign run that fails its verdict at another place than its credit",
             edited(" foreign root 6 ", f"volume kept {FLEET_FLIP}", f"volume kept {FLEET_FLIP.replace('at 1 requests', 'at 9 requests')}"),
             f"foreign root 6 fails a verdict by {FLEET_FLIP.replace('at 1 requests', 'at 9 requests')}, not by its credit {FLEET_FLIP}"),
            ("a hostile scenario under the legal profile", edited(" page-regressed root 4 ", FLEET_HOSTILE["page-regressed"],
                                                                 "profile legal: volume kept pass; credit pass; situations 1 of 1"), None),
            ("a zone-paused run that fails the zone rule",
             edited(" zone-paused root 4 ", f"credit pass; situations {paused} of {paused}", f"credit {FLEET_ZONE_WRITE}; situations 0 of 0"),
             None),
            ("a skipped zone-paused run", [line for line in scenarios if " zone-paused root 6 " not in line], None),
            ("a verdict after the credit",
             edited(" settle root 2 ", "credit pass; ", "credit pass; volume kept FAIL [a rule] at 1; "), None),
            ("a run line cut to its key", [cut(line) if " settle root 2 " in line else line for line in scenarios], None),
            ("a hostile run line cut to its key", [cut(line) if " foreign root 3 " in line else line for line in scenarios], None),
            ("every run line cut to its key", [cut(line) for line in scenarios], None),
            ("a skipped root", [line for line in scenarios if " host-loss root 7 " not in line], None),
            ("a skipped scenario", [line for line in scenarios if " zone-deposed root " not in line], None),
            ("a failed verdict", edited(" stall root 3 ", "volume kept pass", "volume kept FAIL [a rule] at 1"), None),
            ("an unrun credit", edited(" racing root 9 ", "credit pass", "credit unrun [witness takeovers missing]"), None),
            ("a hostile profile", edited(" settle root 2 ", "profile legal", "profile hostile:store-kill"), None),
            ("an unreached situation", edited(situations, ", veto 16,", ", veto 0,"), None),
            ("a short legal count", edited("fleet: scenarios: ", "1856 legal runs", "1855 legal runs"), None),
            ("no fresh processes", [line for line in scenarios if "reported alike by two fresh processes" not in line], None),
            ("a verdict removed", edited(" stall root 3 ", "volume kept pass; ", ""),
             "stall root 3 judges ['one owner per tenure', 'retained set', 'settle or blocker', 'host share', 'untouched shards'] of 3 "
             "situations, the row ['one owner per tenure', 'volume kept', 'retained set', 'settle or blocker', 'host share', "
             "'untouched shards'] of 3"),
            ("another scenario's verdict", edited(" stall root 3 ", "untouched shards pass", "census cap pass"), None),
            ("fewer situations reached than required", edited(" stall root 3 ", "situations 3 of 3", "situations 2 of 3"),
             "stall root 3 reached 2 of 3 situations"),
            ("fewer situations required than the scenario's", edited(" stall root 3 ", "situations 3 of 3", "situations 2 of 2"), None),
            ("a situations line that disagrees with its lines", edited(situations, "veto 16", "veto 17"), None),
            ("a hostile credit with words after its outcome",
             edited(" record-regressed root 2 ", "credit unrun [a hostile profile earns no credit]",
                    "credit unrun [a hostile profile earns no credit] and a pass"), None),
            ("a hostile failure with words after its place",
             edited(" foreign root 2 ", flip, f"{flip} and a pass"), None),
            ("a hostile failure at another place",
             edited(" foreign root 2 ", flip, flip.replace("at 1 requests", "at 2 requests")),
             "foreign root 2 ends in credit FAIL [a recovery requested a flip with no volume lost] at 2 requests under "
             "hostile:foreign-registrant, not its required outcome"),
            ("a hostile run that requires and reaches no situation, with the situations line lowered to agree",
             [unreached.get(line, line) for line in scenarios],
             f"record-regressed root 2 requires 0 situations, the row {held}"),
            ("a second line for a legal member, under another credit, with the situations line raised to agree",
             [*edited(situations, "veto 16", f"veto {16 + racing_reach}"),
              racing.replace("credit pass", "credit unrun [witness takeovers missing]")],
             "the count line names 1856 legal and 80 hostile runs, the lines 1857 and 80"),
            ("a second line for a member with an identity of 15 digits",
             [*scenarios, racing.replace(f"identity {'f1' * 8}", "identity " + "f" * 15)],
             "1 scenario lines are outside the run line's form"),
            ("a hostile line whose root has more digits than an integer conversion takes",
             [*scenarios, foreign.replace(" root 2 ", f" root {'7' * 4301} ")],
             "1 scenario lines are outside the run line's form"),
            ("a count line whose legal count has more digits than an integer conversion takes",
             edited("fleet: scenarios: ", "1856 legal runs", f"{'7' * 4301} legal runs"), None),
            ("a situations line with a count of more digits than an integer conversion takes",
             edited(situations, "veto 16", f"veto {'7' * 4301}"), None),
            ("a count line over roots 1 to 999999999",
             edited("fleet: scenarios: ", "on roots 1 to 16,", "on roots 1 to 999999999,"), None),
            ("a second count line ahead of the witness's, over one root of hostile runs",
             [count.replace("80 hostile", "5 hostile").replace("roots 1 to 16, each replayed to an equal report", "roots 1 to 1, forged"),
              f"fleet: situations reached: veto {reached - 15 * hostile_reach}", *first_root_alone], None),
            ("a second situations line", [f"fleet: situations reached: veto {reached}", *scenarios],
             "2 lines start with 'fleet: situations reached: '"),
            ("a second count line after the witness's", [*scenarios, count.replace("each replayed to an equal report", "forged")],
             "2 lines start with 'fleet: scenarios: '"),
        ):
            with self.subTest(edit=name):
                self.assertNotEqual(lines, scenarios)
                code, report, blocked = self.blocked_in_row("long-run", "fleet-scenarios", others, lines)
                self.assertEqual((code, list(blocked)), (4, ["fleet-scenarios"]), report)
                if reason:
                    self.assertIn(reason, blocked["fleet-scenarios"], report)

    def test_a_failed_skipped_or_unreached_fleet_cycle_blocks_only_its_row(self):
        rows = INVENTORY["qualified"]["long-run"]["rows"]
        others = [line for row in rows if row["id"] != "fleet-cycles" for line in ROW_LINES[row["id"]]]
        cycles = ROW_LINES["fleet-cycles"]
        code, report, blocked = self.blocked("long-run", lines=others + cycles)
        self.assertEqual((code, blocked), (0, {}), report)
        unrun = "untouched shards unrun [a request to an untouched shard was not served before the recovering session was active]"
        self.assertIn(unrun, cycles[0])
        passed = [cycles[0].replace(unrun, "untouched shards pass"), *cycles[1:-1],
                  cycles[-1].replace("passed in 1 runs", "passed in 2 runs")]
        code, report, blocked = self.blocked("long-run", lines=others + passed)
        self.assertEqual((code, blocked), (0, {}), report)

        def edited(old, new):
            lines = [line.replace(old, new, 1) for line in cycles]
            self.assertNotEqual(lines, cycles)
            return lines

        # The judge reads the counts of the composed line by their sum, so a count moved between two names of the line,
        # each still at least 1, is credited.
        moved = edited("host-restart 10, host-loss 12", "host-restart 9, host-loss 13")
        code, report, blocked = self.blocked_in_row("long-run", "fleet-cycles", others, moved)
        self.assertEqual((code, blocked), (0, {}), report)
        persistence, response = "HostOrDevice/qualified-persistence", "HostOrDevice/external-response-observation"
        listed = "covered 2 gap 0 undecided 8 not-required 30; gaps []"

        def gapped(covered, gaps):
            """A census of `covered` covered sites that lists `gaps`."""
            return f"covered {covered} gap {len(gaps)} undecided 8 not-required 30; gaps {json.dumps(gaps)}"

        for name, lines in (
            ("a skipped root", cycles[1:]),
            ("a failed oracle", [cycles[2].replace("host share pass", "host share FAIL [a rule] at 1"), *cycles[:2], *cycles[3:]]),
            ("an inconclusive credit", [cycles[3].replace("credit pass", "credit inconclusive [why]"), *cycles[:3], *cycles[4:]]),
            ("another unrun check", [cycles[4].replace("census cap pass", "census cap unrun [why]"), *cycles[:4], *cycles[5:]]),
            ("a kind never drawn", edited("zone-loss 8", "zone-loss 0")),
            ("an undecided census", edited("undecided 8", "undecided 9")),
            ("no owner change", edited("owner changes 80", "owner changes 0")),
            ("untouched shards never judged", [*cycles[:7], cycles[7].replace("untouched shards pass", unrun), *cycles[8:-1],
                                              cycles[-1].replace("passed in 1 runs", "passed in 0 runs")]),
            ("no boundary control", edited("; boundary controls failed by name", "")),
            ("an untouched total that disagrees with its lines", edited("passed in 1 runs", "passed in 2 runs")),
            ("composed kinds that miss a round", edited("host-restart 10", "host-restart 9")),
            ("a census that places a third site", edited("covered 2 gap 0", "covered 3 gap 0")),
            ("a census that lists a gap it does not count", edited("gaps []", f'gaps ["{persistence}"]')),
            ("a census that lists one gap twice", edited(listed, gapped(0, [persistence] * 2))),
            ("a census that lists a gap at no required site", edited(listed, gapped(1, ["HostOrDevice/decode"]))),
            ("a second line for a root under another credit", [*cycles, cycles[2].replace("credit pass", "credit FAIL [a rule] at 1")]),
            ("a second line for a root with an identity of 15 digits", [*cycles, cycles[2].replace(f"identity {'f1' * 8}", "identity " + "f" * 15)]),
            ("a census that reads both required sites as gaps", edited(listed, gapped(0, [persistence, response]))),
            ("a census that reads one required site covered", edited(listed, gapped(1, [persistence]))),
            ("a census whose gap list nests deeper than the decoder recurses",
             edited(listed, "covered 2 gap 0 undecided 8 not-required 30; gaps " + "[" * 100000 + "]" * 100000)),
            ("a census whose gap list holds a number of more digits than an integer conversion takes",
             edited(listed, f"covered 0 gap 2 undecided 8 not-required 30; gaps [{'7' * 4301}, 1]")),
            ("a totals line whose run count has more digits than an integer conversion takes",
             edited("fleet: cycles: 8 runs", f"fleet: cycles: {'7' * 4301} runs")),
            ("a census whose covered count has more digits than an integer conversion takes",
             edited("covered 2 gap 0", f"covered {'7' * 4301} gap 0")),
            ("a composed count of more digits than an integer conversion takes",
             edited("host-restart 10", f"host-restart {'7' * 4301}")),
            ("a second totals line ahead of the witness's, with no untouched pass",
             ["fleet: cycles: 8 runs of 16 rounds passed and replayed; forged; untouched shards passed in 0 runs; forged", *cycles[:7],
              cycles[7].replace("untouched shards pass", unrun), *cycles[8:]]),
            ("a second composed line ahead of the witness's",
             ["fleet: cycles composed: host-restart 128", *edited("host-restart 10", "host-restart 9")]),
        ):
            with self.subTest(edit=name):
                code, report, blocked = self.blocked_in_row("long-run", "fleet-cycles", others, lines)
                self.assertEqual((code, list(blocked)), (4, ["fleet-cycles"]), report)
        # A census the judge accepts and the witness refuses, ahead of the passing run's: the rule that each closing line
        # stands once is the row's one reason.
        second = ["fleet: cycles census: covered 2 gap 0 undecided 9 not-required 30; gaps []", *cycles]
        code, report, blocked = self.blocked_in_row("long-run", "fleet-cycles", others, second)
        self.assertEqual((code, blocked), (4, {"fleet-cycles": ["2 lines start with 'fleet: cycles census: '"]}), report)
        # A ninth run line in the judge's looser form names no member; the totals line's count of runs refuses it.
        ninth = f"fleet: cycles root 9 profile legal: one owner per tenure pass; credit pass; situations 8 of 8; identity {'f1' * 8}"
        code, report, blocked = self.blocked_in_row("long-run", "fleet-cycles", others, [*cycles, ninth])
        self.assertEqual((code, blocked), (4, {"fleet-cycles": ["the totals line names 8 runs and 1 untouched passes, the lines 9 and 1"]}),
                         report)

    def test_each_drawn_cycle_set_row_credits_its_lines_and_refuses_each_edit_by_its_own_reason(self):
        """Each set row of the drawn cycles credits its passing lines, and each edit of a root's counts or of the
        closing line's totals blocks that row alone with exactly the reasons listed, in the judge's order: a root that
        does not hold its drawn faults or draws more faults than a run has rounds, before the closing line's mismatch
        where the edit moved a sum that line totals, and totals or a run count that disagree with valid root lines,
        beside the member or the witness the edited line matches no longer. The row is also blocked, the judge's
        reason among its reasons, by a missing or second closing line, totals that hold no drawn fault, and a line
        outside the form, the root line's or the closing line's, the bare prefix, or a closing line with no space
        after its colon; a line of a longer prefix is no line of the set."""
        rows = INVENTORY["qualified"]["long-run"]["rows"]
        sets = ("fleet-cycles-delay", "fleet-cycles-errors", "fleet-cycles-reconcilers")
        everything = [line for row in rows for line in ROW_LINES[row["id"]]]
        code, report, blocked = self.blocked("long-run", lines=everything)
        self.assertEqual((code, blocked), (0, {}), report)

        def unheld(root):
            return f"roots ['{root}'] do not hold their drawn faults"

        def closed(runs, totals, lines, sums):
            return f"the closing line names {runs} runs and totals {totals}, the root lines {lines} and {sums}"

        def unwitnessed(name):
            (witness,) = next(row["witnesses"] for row in rows if row["id"] == name)
            return f"missing witness {witness!r}"

        edits = {
            "fleet-cycles-delay": (
                ("root 1: credit pass; link delays 1; delayed rounds 40", "root 1: credit pass; link delays 1; delayed rounds 39",
                 [unheld(1), closed(4, [4, 160, 480], 4, [4, 159, 480])]),
                ("root 1: credit pass; link delays 1; delayed rounds 40 messages 120", "root 1: credit pass; link delays 1; delayed rounds 40 messages 0",
                 [unheld(1), closed(4, [4, 160, 480], 4, [4, 160, 360])]),
                # A root that drew no delay keeps the rule with no delayed round, no message and an empty list, so the
                # sums it moved are the row's one reason; each of the three edits after it breaks one of the three.
                ("root 2: credit pass; link delays 1; delayed rounds 40 messages 120; rounds by delay [40]",
                 "root 2: credit pass; link delays 0; delayed rounds 0 messages 0; rounds by delay []",
                 [closed(4, [4, 160, 480], 4, [3, 120, 360])]),
                ("root 3: credit pass; link delays 1; delayed rounds 40 messages 120; rounds by delay [40]",
                 "root 3: credit pass; link delays 0; delayed rounds 0 messages 5; rounds by delay []",
                 [unheld(3), closed(4, [4, 160, 480], 4, [3, 120, 365])]),
                ("root 3: credit pass; link delays 1; delayed rounds 40 messages 120; rounds by delay [40]",
                 "root 3: credit pass; link delays 0; delayed rounds 1 messages 0; rounds by delay []",
                 [unheld(3), closed(4, [4, 160, 480], 4, [3, 121, 360])]),
                ("root 3: credit pass; link delays 1; delayed rounds 40 messages 120; rounds by delay [40]",
                 "root 3: credit pass; link delays 0; delayed rounds 0 messages 0; rounds by delay [40]",
                 [unheld(3), closed(4, [4, 160, 480], 4, [3, 120, 360])]),
                ("root 4: credit pass; link delays 1; delayed rounds 40 messages 120; rounds by delay [40]",
                 "root 4: credit pass; link delays 2; delayed rounds 40 messages 120; rounds by delay [40, 0]",
                 [unheld(4), closed(4, [4, 160, 480], 4, [5, 160, 480])]),
                ("root 4: credit pass; link delays 1; delayed rounds 40 messages 120; rounds by delay [40]",
                 "root 4: credit pass; link delays 1; delayed rounds 40 messages 120; rounds by delay [39]",
                 [unheld(4)]),
                ("root 4: credit pass; link delays 1; delayed rounds 40 messages 120; rounds by delay [40]",
                 "root 4: credit pass; link delays 17; delayed rounds 680 messages 120; rounds by delay "
                 f"[{', '.join(['40'] * 17)}]",
                 [unheld(4), closed(4, [4, 160, 480], 4, [20, 800, 480])]),
                # Each list below holds another number of delays than the root draws; the one held delay of the first
                # keeps every other member of the rule, and the second lists none.
                ("root 4: credit pass; link delays 1; delayed rounds 40 messages 120; rounds by delay [40]",
                 "root 4: credit pass; link delays 2; delayed rounds 80 messages 120; rounds by delay [80]",
                 [unheld(4), closed(4, [4, 160, 480], 4, [5, 200, 480])]),
                ("root 4: credit pass; link delays 1; delayed rounds 40 messages 120; rounds by delay [40]",
                 "root 4: credit pass; link delays 1; delayed rounds 0 messages 120; rounds by delay []",
                 [unheld(4), closed(4, [4, 160, 480], 4, [4, 120, 480])]),
                ("delayed rounds 160; messages sent under a delay 480", "delayed rounds 161; messages sent under a delay 480",
                 [closed(4, [4, 161, 480], 4, [4, 160, 480])]),
                ("cycles-delay: 4 runs", "cycles-delay: 5 runs",
                 [unwitnessed("fleet-cycles-delay"), closed(5, [4, 160, 480], 4, [4, 160, 480])]),
            ),
            "fleet-cycles-errors": (
                ("root 1: credit pass; error windows 1; failed commands 1", "root 1: credit pass; error windows 1; failed commands 0",
                 [unheld(1), closed(4, [4, 4], 4, [4, 3])]),
                ("root 4: credit pass; error windows 1; failed commands 1", "root 4: credit pass; error windows 0; failed commands 1",
                 [unheld(4), closed(4, [4, 4], 4, [3, 4])]),
                ("root 4: credit pass; error windows 1; failed commands 1", "root 4: credit pass; error windows 17; failed commands 1",
                 [unheld(4), closed(4, [4, 4], 4, [20, 4])]),
                # The root keeps its rule with three failed commands in its one window, so the sum of the failed
                # commands alone moves, and the sum of the windows stays at 4.
                ("root 1: credit pass; error windows 1; failed commands 1", "root 1: credit pass; error windows 1; failed commands 3",
                 [closed(4, [4, 4], 4, [4, 6])]),
                ("error windows 4; failed commands 4", "error windows 4; failed commands 5",
                 [closed(4, [4, 5], 4, [4, 4])]),
                ("error windows 4; failed commands 4", "error windows 5; failed commands 4",
                 [closed(4, [5, 4], 4, [4, 4])]),
                ("cycles-errors: 4 runs", "cycles-errors: 5 runs",
                 [unwitnessed("fleet-cycles-errors"), closed(5, [4, 4], 4, [4, 4])]),
            ),
            "fleet-cycles-reconcilers": (
                # The row's member pattern names four ticked reconcilers, so the edited line is no member of the row.
                ("root 1: credit pass; reconcilers ticked 4", "root 1: credit pass; reconcilers ticked 3",
                 ["skipped members ['root 1']", unheld(1)]),
                ("root 2: credit pass; reconcilers ticked 4; reconciler faults 1 reached 1", "root 2: credit pass; reconcilers ticked 4; reconciler faults 1 reached 0",
                 [unheld(2)]),
                ("root 2: credit pass; reconcilers ticked 4; reconciler faults 1 reached 1", "root 2: credit pass; reconcilers ticked 4; reconciler faults 17 reached 17",
                 [unheld(2), closed(2, [2], 2, [18])]),
                ("reconciler faults 2, each reaching", "reconciler faults 3, each reaching",
                 [closed(2, [3], 2, [2])]),
                ("cycles-reconcilers: 2 runs", "cycles-reconcilers: 3 runs",
                 [unwitnessed("fleet-cycles-reconcilers"), closed(3, [2], 2, [2])]),
            ),
        }
        for name in sets:
            lines = ROW_LINES[name]
            others = [line for row in rows if row["id"] != name for line in ROW_LINES[row["id"]]]
            for old, new, reasons in edits[name]:
                with self.subTest(row=name, edit=new):
                    edited = [line.replace(old, new) for line in lines]
                    self.assertNotEqual(edited, lines)
                    code, report, blocked = self.blocked_in_row("long-run", name, others, edited)
                    self.assertEqual((code, blocked), (4, {name: reasons}), report)
            closing = lines[-1]
            prefix = closing.split(": ")[0] + ": " + closing.split(": ")[1]
            with self.subTest(row=name, edit="a closing line outside the form"):
                outside = [*lines[:-1], prefix + ": forged"]
                code, report, blocked = self.blocked_in_row("long-run", name, others, outside)
                self.assertEqual(list(blocked), [name], report)
                self.assertIn(f"the {prefix} closing line is outside the form", blocked[name], report)
            with self.subTest(row=name, edit="no closing line"):
                code, report, blocked = self.blocked_in_row("long-run", name, others, lines[:-1])
                self.assertEqual(list(blocked), [name], report)
                self.assertIn(f"no {prefix} closing line", blocked[name], report)
            unread = f"1 {prefix} lines are neither root lines in the form nor its closing line"
            for forged in (f"{prefix} root 9: credit pass; forged", f"{prefix} root", prefix):
                with self.subTest(row=name, edit=f"a line outside the form: {forged}"):
                    code, report, blocked = self.blocked_in_row("long-run", name, others, [*lines, forged])
                    self.assertEqual(list(blocked), [name], report)
                    self.assertIn(unread, blocked[name], report)
            with self.subTest(row=name, edit="a closing line with no space"):
                code, report, blocked = self.blocked_in_row("long-run", name, others, [*lines, prefix + ":forged"])
                self.assertEqual(list(blocked), [name], report)
                self.assertIn(f"2 lines start with '{prefix}:'", blocked[name], report)
            with self.subTest(row=name, edit="a second closing line"):
                code, report, blocked = self.blocked_in_row("long-run", name, others, [prefix + ": forged", *lines])
                self.assertEqual(list(blocked), [name], report)
                self.assertIn(f"2 lines start with '{prefix}:'", blocked[name], report)
            with self.subTest(row=name, edit="a line of a longer prefix"):
                longer = [f"{prefix}-x root 1: forged", f"{prefix}root 9"]
                code, report, blocked = self.blocked_in_row("long-run", name, others, [*lines, *longer])
                self.assertEqual((code, blocked), (0, {}), report)
            with self.subTest(row=name, edit="totals with no drawn fault"):
                zeroed = [re.sub(r"(;|,) ([a-z ]+) [0-9]+", r"\1 \2 0", line) if line == closing else line for line in lines]
                code, report, blocked = self.blocked_in_row("long-run", name, others, zeroed)
                self.assertEqual(list(blocked), [name], report)
                self.assertTrue(any("hold no drawn fault" in reason for reason in blocked[name]), report)

    def test_each_check_of_the_fleet_scenarios_judge_blocks_its_row_with_its_own_reasons(self):
        """Each edit of the catalog's lines blocks the row with exactly the reasons listed, so each check of
        `judge_fleet_scenarios` is shown to refuse an input, beside the row's member check where the edited line
        names its member no longer: an edit that also moved a count the judge sums is made beside the matching edit
        of the situations line."""
        rows = INVENTORY["qualified"]["long-run"]["rows"]
        row = next(row for row in rows if row["id"] == "fleet-scenarios")
        others = [line for row in rows if row["id"] != "fleet-scenarios" for line in ROW_LINES[row["id"]]]
        scenarios = ROW_LINES["fleet-scenarios"]
        situations = next(line for line in scenarios if line.startswith("fleet: situations reached: "))
        counted, _, _ = (f"missing witness {witness!r}" for witness in row["witnesses"])
        unrun = "credit unrun [a hostile profile earns no credit]"
        regressed = next(line for line in scenarios if " page-regressed root 5 " in line)
        self.assertIn(f"{unrun}; situations 4 of 4", regressed)
        total = sum(int(item.rsplit(" ", 1)[1]) for item in situations.split(": ", 2)[2].split(", "))
        legal = sum(" profile legal: " in line for line in scenarios)
        self.assertIn("situations 3 of 3", next(line for line in scenarios if " stall root 3 " in line))

        def edited(at, old, new, lines=scenarios):
            after = [line.replace(old, new, 1) if at in line else line for line in lines]
            self.assertNotEqual(after, lines)
            return after

        def judges(verdicts, required):
            kept = ["one owner per tenure", "volume kept", "retained set", "settle or blocker", "host share", "untouched shards"]
            return f"stall root 3 judges {verdicts} of {required} situations, the row {kept} of 3"

        def counts(legals, hostile):
            return f"the count line names {legal} legal and 80 hostile runs, the lines {legals} and {hostile}"

        def unnamed(scenario, root):
            return [f"skipped members ['{scenario} root {root}']", f"unexpected members ['{scenario}']"]

        def strays(stray, runs=79):
            return f"{runs} hostile runs, {stray} among those repeated or outside roots 1 to 16, where the row's hostile scenarios need 80"

        def sums(counted, reached):
            return f"the situations line counts {total + counted}, the lines reached {total + reached}"

        stall = ["one owner per tenure", "volume kept", "retained set", "settle or blocker", "host share", "untouched shards"]
        kill = row["hostile"]["page-regressed"]["verdicts"]
        self.assertEqual(kill, stall[:3] + stall[4:])
        one_fewer = edited(situations, "veto 16", "veto 15")
        for name, lines, reasons in (
            ("a skipped root", [line for line in scenarios if " host-loss root 7 " not in line],
             ["skipped members ['host-loss root 7']", counts(legal - 1, 80), sums(0, -5)]),
            ("a short legal count", edited("fleet: scenarios: ", f"{legal} legal runs", f"{legal - 1} legal runs"),
             [counted, f"the count line names {legal - 1} legal and 80 hostile runs, the lines {legal} and 80"]),
            ("a short hostile count", edited("fleet: scenarios: ", "80 hostile runs", "79 hostile runs"),
             [counted, f"the count line names {legal} legal and 79 hostile runs, the lines {legal} and 80"]),
            ("a verdict removed", edited(" stall root 3 ", "volume kept pass; ", ""), [judges(stall[:1] + stall[2:], 3)]),
            ("another scenario's verdict", edited(" stall root 3 ", "untouched shards pass", "census cap pass"),
             [judges(stall[:5] + ["census cap"], 3)]),
            ("a legal verdict without its word", edited(" stall root 3 ", "volume kept pass", "volume kept"),
             unnamed("stall", 3) + [judges([stall[0], None, *stall[2:]], 3)]),
            ("fewer situations reached than required, and counted so",
             edited(" stall root 3 ", "situations 3 of 3", "situations 2 of 3", one_fewer),
             unnamed("stall", 3) + ["stall root 3 reached 2 of 3 situations"]),
            ("fewer situations required than the scenario's, and counted so",
             edited(" stall root 3 ", "situations 3 of 3", "situations 2 of 2", one_fewer), [judges(stall, 2)]),
            ("a skipped hostile root", [line for line in scenarios if " page-regressed root 5 " not in line],
             ["skipped members ['page-regressed root 5']", counts(legal, 79), strays([]), sums(0, -4)]),
            ("a hostile root run twice in another's place", edited(" page-regressed root 5 ", "root 5", "root 6"),
             ["skipped members ['page-regressed root 5']", "repeated members ['page-regressed root 6']",
              strays([("page-regressed", 6)])]),
            # Each of the two edits below renames one hostile run and leaves 80 distinct runs, the table's scenarios
            # times the roots: the judge lists the run for its root or for its scenario, where the count refuses neither.
            ("a hostile root past the count line's range in another's place", edited(" page-regressed root 5 ", "root 5", "root 17"),
             ["skipped members ['page-regressed root 5']", "unexpected members ['page-regressed root 17']",
              strays([("page-regressed", 17)], 80)]),
            ("a hostile run of a scenario outside the row's table in another's place",
             edited(" page-regressed root 5 ", "page-regressed", "page-renamed"),
             ["skipped members ['page-regressed root 5']", "unexpected members ['page-renamed']",
              f"page-renamed root 5 ends in {unrun} under hostile:store-kill, not its required outcome",
              strays([("page-renamed", 5)], 80)]),
            ("a hostile run that passed", edited(" record-regressed root 2 ", unrun, "credit pass"),
             unnamed("record-regressed", 2)
             + ["record-regressed root 2 ends in credit pass under hostile:store-kill, not its required outcome"]),
            ("a hostile run under another profile", edited(" page-regressed root 5 ", "hostile:store-kill", "hostile:foreign-registrant"),
             unnamed("page-regressed", 5)
             + ["page-regressed root 5 ends in credit unrun [a hostile profile earns no credit] under hostile:foreign-registrant, "
                "not its required outcome"]),
            ("a hostile run that reached fewer situations, and counted so",
             edited(" page-regressed root 5 ", "situations 4 of 4", "situations 3 of 4", one_fewer),
             unnamed("page-regressed", 5) + ["page-regressed root 5 reached 3 of 4 situations"]),
            ("a hostile run that requires fewer situations than the row's, and counted so",
             edited(" page-regressed root 5 ", "situations 4 of 4", "situations 3 of 3", one_fewer),
             ["page-regressed root 5 requires 3 situations, the row 4"]),
            ("a hostile run that names one verdict fewer", edited(" page-regressed root 5 ", "; untouched shards pass", ""),
             [f"page-regressed root 5 judges {kill[:4]}, the row {kill}"]),
            ("a hostile verdict without its word", edited(" page-regressed root 5 ", "volume kept pass", "volume kept"),
             unnamed("page-regressed", 5) + [f"page-regressed root 5 judges {[kill[0], None, *kill[2:]]}, the row {kill}"]),
            ("a hostile run that fails a verdict beside its unrun credit",
             edited(" page-regressed root 5 ", "volume kept pass", "volume kept FAIL [a rule] at 1"),
             unnamed("page-regressed", 5)
             + ["page-regressed root 5 fails a verdict by FAIL [a rule] at 1, not by its credit unrun [a hostile profile earns no credit]"]),
            ("a situations line that disagrees with its lines", edited(situations, "veto 16", "veto 17"), [sums(1, 0)]),
        ):
            with self.subTest(edit=name):
                code, report, blocked = self.blocked_in_row("long-run", "fleet-scenarios", others, lines)
                self.assertEqual((code, blocked), (4, {"fleet-scenarios": reasons}), report)

        # The judge alone, over a row whose table lacks a scenario the lines run: each of its lines is refused.
        judge = select_tests.judge_fleet_scenarios
        self.assertEqual(judge(row, scenarios), [])
        unlisted = dict(row, judged=[dict(group, scenarios=[name for name in group["scenarios"] if name != "stall"])
                                     for group in row["judged"]])
        self.assertEqual(judge(unlisted, scenarios), [f"stall root {root} is no legal scenario of the row" for root in range(1, 17)])

    def test_each_check_of_the_fleet_cycles_judge_blocks_its_row_with_its_own_reasons(self):
        """Each edit of the drawn cycles' lines blocks the row with exactly the reasons listed, so each check of
        `judge_fleet_cycles` is shown to refuse an input, beside the witness the edit also misses."""
        rows = INVENTORY["qualified"]["long-run"]["rows"]
        row = next(row for row in rows if row["id"] == "fleet-cycles")
        others = [line for row in rows if row["id"] != "fleet-cycles" for line in ROW_LINES[row["id"]]]
        cycles = ROW_LINES["fleet-cycles"]
        census, composed, totals = (f"missing witness {witness!r}" for witness in row["witnesses"])

        def edited(old, new):
            lines = [line.replace(old, new, 1) for line in cycles]
            self.assertNotEqual(lines, cycles)
            return lines

        def counted(runs, passes, lines, untouched):
            return f"the totals line names {runs} runs and {passes} untouched passes, the lines {lines} and {untouched}"

        def placed(covered, gap, gaps):
            return f"the census places {covered} covered and {gap} gap of 2 sites and lists gaps {gaps}"

        persistence = "HostOrDevice/qualified-persistence"
        unrequired = "HostOrDevice/decode"
        # An interpreter that converts an integer of any length, by its release or under `PYTHONINTMAXSTRDIGITS=0`,
        # decodes the long number below, and the judge then names the list it refuses where it otherwise names `None`.
        try:
            long = json.loads(f"[{'7' * 4301}]")
        except ValueError:
            long = None
        listed = "covered 2 gap 0 undecided 8 not-required 30; gaps []"
        for name, lines, reasons in (
            ("a skipped root", cycles[1:], ["skipped members ['root 1']", counted(8, 1, 7, 1)]),
            # The eight passing lines stand as they were, so the line the judge cannot read is the row's one reason.
            ("a second line for a root under another credit", [*cycles, cycles[2].replace("credit pass", "credit FAIL [a rule] at 1")],
             ["1 cycles lines are outside the form of a passing legal run"]),
            ("a run count that disagrees with its lines", edited("fleet: cycles: 8 runs", "fleet: cycles: 7 runs"),
             [totals, counted(7, 1, 8, 1), "the composed kinds count 128 rounds, 7 runs of 16 rounds",
              "the composed kinds ['zone-loss'] count more rounds than the 7 runs draw at most"]),
            ("a kind drawn more often than once a run, the rounds summed as before",
             [line.replace("host-restart 10", "host-restart 2") for line in edited("volume-loss-released 1", "volume-loss-released 9")],
             ["the composed kinds ['volume-loss-released'] count more rounds than the 8 runs draw at most"]),
            ("control-plane outages past two a run, the rounds summed as before",
             [line.replace("host-restart 10", "host-restart 1") for line in edited("control-plane-outage 8", "control-plane-outage 17")],
             ["the composed kinds ['control-plane-outage'] count more rounds than the 8 runs draw at most"]),
            # Neither count of the repeated name is past the cap of 8, so no one item of the line shows the ten rounds.
            ("a capped kind named twice, each count within the cap and the rounds summed as before",
             [line.replace("host-restart 10", "host-restart 8").replace("volume-loss-released 1", "volume-loss-released 1, zone-loss 5")
              for line in edited("zone-loss 8", "zone-loss 5")],
             [composed, "the composed kinds ['zone-loss'] count more rounds than the 8 runs draw at most"]),
            ("an untouched total that disagrees with its lines", edited("passed in 1 runs", "passed in 2 runs"), [counted(8, 2, 8, 1)]),
            ("a kind never drawn", edited("zone-loss 8", "zone-loss 0"), [composed, "the composed kinds count 120 rounds, 8 runs of 16 rounds"]),
            ("composed kinds that miss a round", edited("host-restart 10", "host-restart 9"),
             ["the composed kinds count 127 rounds, 8 runs of 16 rounds"]),
            ("a census that places a third site", edited("covered 2 gap 0", "covered 3 gap 0"), [census, placed(3, 0, [])]),
            ("a census that lists a gap it does not count", edited("gaps []", f'gaps ["{persistence}"]'),
             [census, placed(2, 0, [persistence])]),
            ("a census that lists one gap twice",
             edited(listed, f'covered 0 gap 2 undecided 8 not-required 30; gaps ["{persistence}", "{persistence}"]'),
             [census, placed(0, 2, [persistence] * 2)]),
            # The counts add up in each census below, so the gap list alone is what the judge refuses.
            ("a census that lists a gap at no required site",
             edited(listed, f'covered 1 gap 1 undecided 8 not-required 30; gaps ["{unrequired}"]'),
             [census, placed(1, 1, [unrequired])]),
            ("a census that lists a gap beside a name at no required site",
             edited(listed, f'covered 1 gap 1 undecided 8 not-required 30; gaps ["{persistence}", "{unrequired}"]'),
             [census, placed(1, 1, [persistence, unrequired])]),
            ("a census that counts two gaps and lists one beside a name at no required site",
             edited(listed, f'covered 0 gap 2 undecided 8 not-required 30; gaps ["{persistence}", "{unrequired}"]'),
             [census, placed(0, 2, [persistence, unrequired])]),
            ("a census whose gap list nests deeper than the decoder recurses",
             edited(listed, "covered 2 gap 0 undecided 8 not-required 30; gaps " + "[" * 100000 + "]" * 100000),
             [census, placed(2, 0, None)]),
            ("a census whose gap list holds a number of more digits than an integer conversion takes",
             edited(listed, f"covered 2 gap 0 undecided 8 not-required 30; gaps [{'7' * 4301}]"),
             [census, placed(2, 0, long)]),
        ):
            with self.subTest(edit=name):
                code, report, blocked = self.blocked_in_row("long-run", "fleet-cycles", others, lines)
                self.assertEqual((code, blocked), (4, {"fleet-cycles": reasons}), report)

    def test_the_fleet_scenarios_table_refuses_each_malformed_entry(self):
        """The row's table of judged verdicts and hostile outcomes is refused when a scenario stands in two groups or
        in both tables, a group is no table or its verdicts, scenarios or situations are malformed, a table is empty
        beside members that name the other table's scenarios alone, or a hostile outcome is no table, names the legal
        profile or no credit, holds a profile or a credit that is no string, or lacks its verdicts or names one twice."""
        self.assertIsNone(select_tests.check_inventory(COMMITTED))
        refusal = "row fleet-scenarios needs a judged table of unique scenarios and the hostile outcomes"

        def members(row, hostile):
            """The members of `row` that name a scenario of its hostile table, or with `hostile` false of its judged one."""
            return [member for member in row["members"] if (member.rsplit(" root ", 1)[0] in row["hostile"]) == hostile]

        edits = {
            "a scenario in two groups": lambda row: row["judged"][1]["scenarios"].append(row["judged"][0]["scenarios"][0]),
            "a scenario judged and hostile": lambda row: row["judged"][0]["scenarios"].append("foreign"),
            "a group with a repeated verdict": lambda row: row["judged"][0]["verdicts"].append(row["judged"][0]["verdicts"][0]),
            "a group without scenarios": lambda row: row["judged"][0].pop("scenarios"),
            "a group with a negative situation count": lambda row: row["judged"][0].update(situations=-1),
            "a group with a situation count that is no number": lambda row: row["judged"][0].update(situations="3"),
            "a judged group that is no table": lambda row: row["judged"].append("stall"),
            # The members beside an empty table name the other table's scenarios alone, so the two tables hold exactly
            # the scenarios the members name and the empty table is all the row breaks.
            "an empty judged table": lambda row: row.update(members=members(row, True), judged=[]),
            "an empty hostile table": lambda row: row.update(members=members(row, False), hostile={}),
            "a hostile outcome under the legal profile": lambda row: row["hostile"]["foreign"].update(profile="legal"),
            "a hostile outcome with no credit": lambda row: row["hostile"]["foreign"].update(credit=""),
            "a hostile outcome whose profile is no string": lambda row: row["hostile"]["foreign"].update(profile=1),
            "a hostile outcome whose credit is no string": lambda row: row["hostile"]["foreign"].update(credit=1),
            "a hostile outcome that is no table": lambda row: row["hostile"].update(foreign="FAIL"),
            "a hostile outcome with a negative situation count": lambda row: row["hostile"]["foreign"].update(situations=-1),
            "a hostile outcome with no situation count": lambda row: row["hostile"]["foreign"].pop("situations"),
            "a hostile outcome without its verdicts": lambda row: row["hostile"]["foreign"].pop("verdicts"),
            "a hostile outcome with a repeated verdict": lambda row: row["hostile"]["foreign"]["verdicts"].append(
                row["hostile"]["foreign"]["verdicts"][0]),
        }
        for name, edit in edits.items():
            with self.subTest(edit=name):
                inventory = copy.deepcopy(COMMITTED)
                edit(fleet_row(inventory, "fleet-scenarios"))
                self.assertEqual((select_tests.check_inventory(inventory) or "")[:len(refusal)], refusal)

    def test_an_edited_slot_reuse_line_blocks_only_its_row(self):
        rows = INVENTORY["qualified"]["long-run"]["rows"]
        others = [line for row in rows if row["id"] != "slot-reuse-cycles" for line in ROW_LINES[row["id"]]]
        cycles = ROW_LINES["slot-reuse-cycles"]
        totals = cycles[-1]
        for name, before, after in (
            ("a replacement short", totals, totals.replace("replacements 384 ", "replacements 383 ")),
            ("a replacement extra", totals, totals.replace("replacements 384 ", "replacements 385 ")),
            ("a drop extra", totals, totals.replace(" drops 384 ", " drops 385 ")),
            ("a drop short", totals, totals.replace(" drops 384 ", " drops 383 ")),
            ("no preempt", totals, totals.replace(" preempts 9 ", " preempts 0 ")),
            ("a fourth live attach", totals, totals.replace(" live-max 3;", " live-max 4;")),
            ("two live attaches", totals, totals.replace(" live-max 3;", " live-max 2;")),
            ("a failed verdict", cycles[0], cycles[0].replace("containment pass", "containment FAIL [a rule] at cycle 1")),
        ):
            with self.subTest(edit=name):
                self.assertNotEqual(before, after)
                edited = [after if line == before else line for line in cycles]
                code, report, blocked = self.blocked("long-run", lines=others + edited)
                self.assertEqual((code, list(blocked)), (4, ["slot-reuse-cycles"]), report)

    def test_a_fleet_cycle_line_names_every_verdict_in_order_and_all_eight_situations(self):
        rows = INVENTORY["qualified"]["long-run"]["rows"]
        others = [line for row in rows if row["id"] != "fleet-cycles" for line in ROW_LINES[row["id"]]]
        cycles = ROW_LINES["fleet-cycles"]
        for name, old, new in (
            ("fewer situations reached", "situations 8 of 8", "situations 7 of 8"),
            ("a verdict removed", "census cap pass; ", ""),
            ("verdicts out of order", "volume kept pass; retained set pass", "retained set pass; volume kept pass"),
        ):
            with self.subTest(edit=name):
                self.assertIn(old, cycles[1])
                lines = [cycles[1].replace(old, new), cycles[0], *cycles[2:]]
                code, report, blocked = self.blocked("long-run", lines=others + lines)
                self.assertEqual((code, list(blocked)), (4, ["fleet-cycles"]), report)

    def test_a_missing_or_repeated_witness_blocks_its_row(self):
        lines = [line for row in INVENTORY["qualified"]["campaigns"]["rows"] for line in ROW_LINES[row["id"]]]
        dropped = [line for line in lines if not line.startswith("bundle: ")]
        code, report, blocked = self.blocked("campaigns", lines=dropped)
        self.assertEqual(code, 4, report)
        self.assertEqual(list(blocked), ["worker-campaigns"])
        self.assertTrue(blocked["worker-campaigns"][0].startswith("missing witness '^bundle: "), blocked)
        code, report, blocked = self.blocked("campaigns", lines=lines + lines[:1])
        self.assertTrue(blocked["worker-campaigns"][0].startswith("repeated witness '^bundle: "), blocked)
        unarmed = [line for line in lines if not line.startswith("bundle: contended ")]
        self.assertEqual(len(unarmed), len(lines) - 1)
        code, report, blocked = self.blocked("campaigns", lines=unarmed)
        self.assertEqual((code, list(blocked)), (4, ["worker-campaigns"]), report)
        self.assertTrue(blocked["worker-campaigns"][0].startswith("missing witness '^bundle: contended "), blocked)
        gate = [line for line in ROW_LINES["long-run-gate"] if not line.startswith("long-run: mixed witnesses")]
        others = [line for row in INVENTORY["qualified"]["long-run"]["rows"] if row["id"] != "long-run-gate" for line in ROW_LINES[row["id"]]]
        code, report, blocked = self.blocked("long-run", lines=gate + others)
        self.assertEqual(list(blocked), ["long-run-gate"], report)
        self.assertIn("missing witness '^long-run: mixed witnesses", blocked["long-run-gate"][0])

    def test_a_short_pinned_count_or_a_skipped_pinned_run_blocks_only_fleet_replay(self):
        """The witness of `fleet-replay` fixes the count of pinned digests, and each pinned run is a member: a count one
        short, or a run left out, blocks that row alone, by the witness or by the member's name."""
        rows = INVENTORY["qualified"]["campaigns"]["rows"]
        others = [line for row in rows if row["id"] != "fleet-replay" for line in ROW_LINES[row["id"]]]
        pinned = ROW_LINES["fleet-replay"]
        self.assertEqual(len(pinned), 12)
        witness, = next(row for row in rows if row["id"] == "fleet-replay")["witnesses"]
        code, report, blocked = self.blocked("campaigns", lines=others + pinned)
        self.assertEqual((code, blocked), (0, {}), report)
        for name, lines, reason in (
            ("a short count", [line.replace("11 pinned digests", "10 pinned digests") for line in pinned], f"missing witness {witness!r}"),
            ("a skipped wave", [line for line in pinned if " pinned wave root 2:" not in line], "skipped members ['wave root 2']"),
            ("a skipped handoff", [line for line in pinned if " pinned planned-handoff root 2:" not in line],
             "skipped members ['planned-handoff root 2']"),
        ):
            with self.subTest(edit=name):
                self.assertEqual(len(lines), 12 if name == "a short count" else 11)
                self.assertNotEqual(lines, pinned)
                code, report, blocked = self.blocked("campaigns", lines=others + lines)
                self.assertEqual((code, blocked), (4, {"fleet-replay": [reason]}), report)

    def test_an_unreached_or_feature_short_kernel_leaves_its_isa_row_uncredited(self):
        """A kernel that did not run, ran on a host short of one feature of its predicate, or printed its line twice
        leaves its row blocked while the scalar result checks pass and every other row credits."""
        lines = [line for row in INVENTORY["qualified"]["isa-x86-64"]["rows"] for line in ROW_LINES[row["id"]]]
        hmac = ROW_LINES["x86-hmac-16"][0]
        for name, replacement in (
            ("unreached", f"isa: hmac-wide-16 unreached; {X86_HMAC}"),
            ("zero count", f"isa: hmac-wide-16 ran 0 times; {X86_HMAC}"),
            ("feature short", hmac.replace("avx512bw=true", "avx512bw=false")),
            ("another architecture", "isa: hmac-wide-16 unreached; host aarch64 lacks x86_64"),
            ("another batch's count", hmac.replace("hmac-wide-16", "hmac-wide-15")),
        ):
            with self.subTest(witness=name):
                code, report, blocked = self.blocked("isa-x86-64", lines=[replacement if line == hmac else line for line in lines])
                self.assertEqual(code, 4, report)
                self.assertIn("x86-hmac-16", blocked, report)
                self.assertTrue(blocked["x86-hmac-16"][0].startswith("missing witness '^isa: hmac-wide-16 ran "), blocked)
                self.assertLessEqual(set(blocked), {"x86-hmac-15", "x86-hmac-16"}, blocked)
        code, report, blocked = self.blocked("isa-aarch64", lines=[
            line for row in INVENTORY["qualified"]["isa-aarch64"]["rows"] for line in ROW_LINES[row["id"]]
            if not line.startswith("isa: sha2-three ")])
        self.assertEqual((code, list(blocked)), (4, ["aarch64-sha2-chains"]), report)
        self.assertIn("missing witness '^isa: sha2-three ran ", blocked["aarch64-sha2-chains"][0])

    def test_a_skipped_unexpected_or_repeated_member_blocks_its_row(self):
        rows = INVENTORY["qualified"]["long-run"]["rows"]
        seeds = ROW_LINES["scaled-seeds"]
        other = [line for row in rows if row["id"] != "scaled-seeds" for line in ROW_LINES[row["id"]]]
        for name, members, reason in (
            ("skipped", [line for line in seeds if " seed 3 " not in line], "skipped members ['units=64 slots=16 chunk=8192 reserve=2 seed 3']"),
            ("unexpected", seeds + [seeds[0].replace(" seed 0 ", " seed 12 ")], "unexpected members ['units=64 slots=16 chunk=8192 reserve=2 seed 12']"),
            ("repeated", seeds + seeds[1:2], "repeated members ['units=64 slots=16 chunk=8192 reserve=2 seed 1']"),
        ):
            with self.subTest(member=name):
                code, report, blocked = self.blocked("long-run", lines=other + members)
                self.assertEqual(code, 4, report)
                self.assertEqual(blocked, {"scaled-seeds": [reason]}, report)
        by_id = {row["id"]: row for row in rows}
        self.assertEqual(select_tests.members_of(by_id["scaled-seeds"]), [f"units=64 slots=16 chunk=8192 reserve=2 seed {seed}" for seed in range(12)])
        self.assertEqual(len(select_tests.members_of(by_id["scaled-geometries"])), 24)
        first = INVENTORY["qualified"]["campaigns"]["rows"][1]["members"][0]
        code, report, blocked = self.blocked("campaigns", lines=ROW_LINES["worker-campaigns"] + ROW_LINES["history-cohorts"][1:] + ROW_LINES["fleet-replay"])
        self.assertEqual((code, blocked), (4, {"history-cohorts": [f"skipped members ['{first}']"]}), report)

    def test_a_row_line_printed_by_another_rows_case_blocks_only_that_row(self):
        rows = INVENTORY["qualified"]["campaigns"]["rows"]
        for moved in rows:
            with self.subTest(row=moved["id"]):
                other = next(row for row in rows if row is not moved and not set(row["tests"]) & set(moved["tests"]))
                kept = [line for row in rows if row is not moved for line in ROW_LINES[row["id"]]]
                output = self.qualified_output("campaigns", lines=kept)
                outcome = f"test {other['tests'][0]} ... ok\n"
                self.assertIn(outcome, output)
                output = output.replace(outcome, "".join(f"{line}\n" for line in ROW_LINES[moved["id"]]) + outcome, 1)
                code, report = self.qualified("campaigns", output=output)
                self.assertEqual(code, 4, report)
                self.assertEqual([row["id"] for row in report["rows"] if not row["credited"]], [moved["id"]])

    def test_a_row_line_between_its_cases_start_and_outcome_lines_is_its_own(self):
        rows = INVENTORY["qualified"]["campaigns"]["rows"]
        selection = select_tests.selection_of(INVENTORY["qualified"]["campaigns"])
        output = self.qualified_output("campaigns")
        for row in rows:
            for line in ROW_LINES[row["id"]]:
                output = output.replace(f"{line}\n", "", 1)
            started = f"test {row['tests'][0]} ... "
            printed = "".join(f"{line}\n" for line in ROW_LINES[row["id"]])
            output = output.replace(f"{started}ok\n", f"{started}{printed}ok\n", 1)
        self.assertEqual(len(re.findall(r"^ok$", output, re.M)), len(rows))
        code, report = self.qualified("campaigns", output=output)
        self.assertEqual((code, [row["credited"] for row in report["rows"]]), (0, [True] * len(rows)), report)
        self.assertEqual(len(selection), report["targets"][next(iter(report["targets"]))]["executed"])

    def inline_rows(self, lane, place):
        """LANE's run with each row's lines moved from before its first test's outcome to `place(started, printed)`,
        the text that replaces that test's one-line outcome."""
        output = self.qualified_output(lane, lines=[])
        for row in INVENTORY["qualified"][lane]["rows"]:
            started = f"test {row['tests'][0]} ... "
            printed = "".join(f"{line}\n" for line in ROW_LINES[row["id"]])
            output = output.replace(f"{started}ok\n", place(started, printed), 1)
        return output

    def test_a_case_ends_at_its_last_outcome_that_arrives_alone(self):
        rows = INVENTORY["qualified"]["campaigns"]["rows"]
        output = self.inline_rows("campaigns", lambda started, printed: f"{started}\nok\n{printed}ok\n")
        code, report = self.qualified("campaigns", output=output)
        self.assertEqual((code, [row["credited"] for row in report["rows"]]), (0, [True] * len(rows)), report)
        output = self.inline_rows("campaigns", lambda started, printed: f"{started}\nok\n{printed}")
        code, report = self.qualified("campaigns", output=output)
        self.assertEqual((code, [row["credited"] for row in report["rows"]]), (4, [False] * len(rows)), report)

    def test_a_witness_in_a_start_with_no_outcome_credits_no_later_pass(self):
        rows = INVENTORY["qualified"]["campaigns"]["rows"]
        output = self.inline_rows("campaigns", lambda started, printed: f"{started}{printed}{started}ok\n")
        code, report = self.qualified("campaigns", output=output)
        self.assertEqual(code, 4, report)
        self.assertEqual([row["credited"] for row in report["rows"]], [False] * len(rows), report)

    def test_a_custom_harness_lane_credits_no_line_printed_before_its_banner(self):
        """A sim_worker lane gives an outcome the lines since the worker's `running` banner or the previous outcome,
        so a row's line printed before the banner, outside every case, credits no row."""
        lane = "campaigns"
        rows = INVENTORY["qualified"][lane]["rows"]
        self.assertFalse(select_tests.libtest_lane(INVENTORY["qualified"][lane]))
        output = self.qualified_output(lane)
        for row in rows:
            with self.subTest(row=row["id"]):
                line = ROW_LINES[row["id"]][-1]
                moved = output.replace(f"{line}\n", "", 1).replace("\nrunning ", f"\n{line}\nrunning ", 1)
                self.assertNotEqual(moved, output)
                code, report = self.qualified(lane, output=moved)
                self.assertEqual(code, 4, report)
                self.assertFalse(next(entry for entry in report["rows"] if entry["id"] == row["id"])["credited"], report)

    def test_a_libtest_integration_target_is_framed_like_the_library(self):
        """Only a target the crate's manifest declares `harness = false` runs the crate's own harness; every other
        target, a libtest integration target included, runs libtest and takes only lines inside a case's start and
        outcome."""
        self.assertEqual(select_tests.custom_harnesses("kestrike"), {"sim_worker"})
        for target, framed in (("kestrike", True), ("store_history", True), ("sim_worker", False)):
            with self.subTest(target=target):
                self.assertEqual(select_tests.libtest_lane({"crate": "kestrike", "target": target}), framed)

    def test_a_library_lane_credits_only_lines_inside_its_cases_start_and_outcome(self):
        lane = "search-nightly"
        self.assertTrue(select_tests.libtest_lane(INVENTORY["qualified"][lane]))
        rows = INVENTORY["qualified"][lane]["rows"]
        code, report = self.qualified(lane, output=self.qualified_output(lane))
        self.assertEqual((code, [row["credited"] for row in report["rows"]]), (0, [True] * len(rows)), report)
        output = self.inline_rows(lane, lambda started, printed: f"{printed}{started}ok\n")
        code, report = self.qualified(lane, output=output)
        self.assertEqual(code, 4, report)
        self.assertEqual([row["credited"] for row in report["rows"]],
                         [not row.get("witnesses") and "bound" not in row and "members" not in row for row in rows], report)

    def test_a_skipped_or_duplicate_selection_blocks_the_lane_and_its_row(self):
        selection = select_tests.selection_of(INVENTORY["qualified"]["campaigns"])
        listed = len(QUALIFIED_LISTED["campaigns"])
        skipped = self.qualified_output("campaigns", ran=selection[1:], filtered=listed - len(selection) + 1)
        code, report = self.qualified("campaigns", output=skipped)
        self.assertEqual(code, 4, report)
        self.assertIn(f"executed {len(selection) - 1} of {len(selection)} runnable tests", report["reason"])
        self.assertEqual([row["id"] for row in report["rows"] if not row["credited"]], ["worker-campaigns"])
        self.assertIn(f"tests ['{selection[0]}'] did not pass", report["rows"][0]["reasons"][0])
        duplicate = self.qualified_output("campaigns", ran=selection + selection[:1], filtered=listed - len(selection))
        code, report = self.qualified("campaigns", output=duplicate)
        self.assertEqual(code, 4, report)
        self.assertFalse(report["credited"], report)
        self.assertIn(f"executed {len(selection) + 1} of {len(selection)} runnable tests", report["reason"])
        self.assertEqual([(row["id"], row["credited"]) for row in report["rows"]],
                         [("worker-campaigns", False), ("history-cohorts", True), ("fleet-replay", True)])
        self.assertEqual(report["rows"][0]["reasons"], [f"tests ['{selection[0]}'] ran more than once"])

    def test_consumes_doc_test_summaries_like_any_target(self):
        doc_header = "   Doc-tests kestrike"
        doc_tests = ["crates/kestrike/src/storage/os.rs - storage::os::Platform (line 146)"]
        declared = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        base = [
            "listing", "--cfg", "ordinary", "--crate", "kestrike",
            "--target", "kestrike", "--target", "doc:kestrike",
            "--list", self.file("list", listing(ORDINARY_RUNNABLE + declared, ORDINARY_HEADER) + listing(doc_tests, doc_header)),
            "--ignored", self.file("ignored", listing(declared, ORDINARY_HEADER) + listing([], doc_header)),
        ]
        run = f"{ordinary_run()}{doc_header}\n{outcomes(doc_tests)}{summary(1, 0, 0)}\n"
        code, report = self.select("run", *base[1:], "--output", self.file("output", run), "--exit", "0")
        self.assertEqual(code, 0, report)
        self.assertEqual(report["targets"]["doc:kestrike"]["executed"], 1)
        merged = f"{run}{summary(0, 0, 0)}\n"
        code, report = self.select("run", *base[1:], "--output", self.file("output", merged), "--exit", "0")
        self.assertEqual(code, 0, report)
        code, report = self.select("run", *base[1:], "--output", self.file("output", ordinary_run()), "--exit", "0")
        self.assertEqual(code, 4, report)

    def test_a_mode_suffix_on_an_outcome_line_maps_to_the_listed_bare_name(self):
        # The lines libtest prints for a should_panic test, a compile_fail
        # doc-test and a no_run doc-test of `campaign-supervisor`.
        header = "     Running unittests src/lib.rs (target/debug/deps/campaign_supervisor-f73d96a7c4a05f19)"
        doc_header = "   Doc-tests campaign_supervisor"
        panicking = "record::stored_tests::a_record_for_another_stores_directory_panics"
        plain = "record::stored_tests::typed_replacement_checks_the_bound_before_mutation"
        docs = [
            "crates/campaign-supervisor/src/record/identity.rs - record::identity::JobId (line 22)",
            "crates/campaign-supervisor/src/store/mod.rs - store (line 43)",
            "crates/campaign-supervisor/src/record/identity.rs - record::identity::JobId (line 15)",
        ]
        declared = INVENTORY["ordinary"]["campaign-supervisor"]["ignored"]["campaign_supervisor"]
        doc_listing = f"{doc_header}\n{docs[1]}: test\n{docs[2]}: test\n\n2 tests, 0 benchmarks\n{docs[0]}: test\n\n1 test, 0 benchmarks\n"
        base = [
            "--cfg", "ordinary", "--crate", "campaign-supervisor",
            "--target", "campaign_supervisor", "--target", "doc:campaign_supervisor",
            "--list", self.file("list", listing([plain, panicking] + declared, header) + doc_listing),
            "--ignored", self.file("ignored", listing(declared, header) + listing([], doc_header)),
        ]
        run = (
            f"{header}\ntest {plain} ... ok\ntest {panicking} - should panic ... ok\n"
            f"{outcomes([], declared)}{summary(2, 0, len(declared))}\n{doc_header}\n"
            f"test {docs[1]} - compile ... ok\ntest {docs[2]} ... ok\n{summary(2, 0, 0)}\n"
            f"test {docs[0]} - compile fail ... ok\n{summary(1, 0, 0)}\n"
        )
        code, report = self.select("listing", *base)
        self.assertEqual(code, 0, report)
        self.assertEqual(report["targets"]["doc:campaign_supervisor"]["listed"], 3)
        code, report = self.select("run", *base, "--output", self.file("output", run), "--exit", "0")
        self.assertEqual(code, 0, report)
        self.assertEqual(report["targets"]["campaign_supervisor"]["executed"], 2)
        self.assertEqual(report["targets"]["doc:campaign_supervisor"]["executed"], 3)
        other = run.replace(f"test {panicking} - should panic ... ok", f"test {panicking} - benchmark ... ok")
        code, report = self.select("run", *base, "--output", self.file("output", other), "--exit", "0")
        self.assertEqual(code, 4, report)
        self.assertIn("executed tests outside the listing", report["reason"])
        footer = f"\n{len(declared) + 2} tests, 0 benchmarks\n"
        twice = listing([plain, panicking] + declared, header).replace(footer, footer * 2)
        code, report = self.select("listing", *base[:8], "--list", self.file("twice", twice + doc_listing), *base[10:])
        self.assertEqual(code, 2, report)
        self.assertIn("two test count footers", report["reason"])

    def test_rejects_a_failed_or_repeated_outcome_under_a_clean_summary(self):
        declared = INVENTORY["loom"]["credit_model"]
        ran = [name for name in declared["tests"] if name not in declared["ignored"]]
        failed = f"{LOOM_HEADER}\n{outcomes(ran, declared['ignored'], failed=ran[:1])}{LOOM_SUMMARY}\n"
        code, report = self.loom(output=failed)
        self.assertEqual(code, 4, report)
        self.assertIn("failed outcomes", report["reason"])
        repeated = f"{LOOM_HEADER}\n{outcomes(ran + ran[:1], declared['ignored'])}{LOOM_SUMMARY}\n"
        code, report = self.loom(output=repeated)
        self.assertEqual(code, 4, report)
        self.assertIn(f"{CREDIT_MODEL_TESTS + 1} executed outcomes", report["reason"])

    def test_rejects_an_ordinary_listing_without_runnable_tests(self):
        code, report = self.ordinary(runnable=[])
        self.assertEqual(code, 3, report)
        self.assertIn("runnable", report["reason"])

    def test_an_ordinary_run_executes_the_listed_tests(self):
        ignored = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        other = ORDINARY_RUNNABLE[2:] + [f"storage::witness_tests::case_{index}" for index in range(2)]
        code, report = self.ordinary(output=ordinary_run(runnable=other))
        self.assertEqual(code, 4, report)
        self.assertIn("executed tests outside the listing", report["reason"])
        code, report = self.ordinary(output=f"{ORDINARY_HEADER}\n{summary(len(ORDINARY_RUNNABLE), 0, len(ignored))}\n")
        self.assertEqual(code, 4, report)
        self.assertIn(f"0 executed outcomes for a summary of {len(ORDINARY_RUNNABLE)}", report["reason"])
        swapped = ordinary_run(
            runnable=ORDINARY_RUNNABLE[:1] + ignored[:1] + ORDINARY_RUNNABLE[2:],
            ignored=[ORDINARY_RUNNABLE[1]] + ignored[1:],
        )
        code, report = self.ordinary(output=swapped)
        self.assertEqual(code, 4, report)
        self.assertIn("executed tests outside the listing", report["reason"])
        code, report = self.ordinary(output=ordinary_run(runnable=ORDINARY_RUNNABLE[:1] * 2 + ORDINARY_RUNNABLE[2:]))
        self.assertEqual(code, 4, report)
        self.assertIn("omits listed executed tests", report["reason"])

    def written_into(self, name, pieces, word="ok", run=None):
        """An ordinary run whose outcome line of `name`, its word `word`, reads `pieces` instead."""
        run = ordinary_run() if run is None else run
        line = f"test {name} ... {word}\n"
        self.assertEqual(run.count(line), 1, name)
        return run.replace(line, pieces)

    def test_an_outcome_line_another_writer_wrote_into_counts_with_its_summary(self):
        """libtest writes an outcome line in three writes: `test NAME ... `, the word and the line break. Another
        writer on the same file or pipe, a child of some case on the standard error it inherits, can write ahead
        of the first and between any two, so the line no longer reads as an outcome while each of libtest's three
        writes stands whole. The shapes here are those the three writes admit: the other writer's text ahead of
        the name, between the name and the word and behind the word, with a line break of its own and without.
        The judge counts such a case where the name's write stands on a line of its target, the word stands behind
        it ahead of libtest's next line, and the summary counts the case: it credits the run and names the case
        under `mixed`."""
        control, plain, ignored = REQUIRED["tests"][0], UNRELATED[0], ORDINARY_IGNORED[0]
        foreign = "the record is no JSON of the record domain"
        for shape, name, word, pieces in (
            ("ahead of the name, between it and the word, and behind the word", plain, "ok",
             f"campaign disposetest {plain} ... : ok{foreign}\n\n"),
            ("the same in a required control", control, "ok", f"campaign disposetest {control} ... : ok{foreign}\n\n"),
            ("ahead of the name alone", control, "ok", f"campaign disposetest {control} ... ok\n"),
            ("behind the word alone", plain, "ok", f"test {plain} ... ok{foreign}\n\n"),
            ("between the name and the word", plain, "ok", f": test {plain} ... {foreign}ok\n"),
            ("a line break between the name and the word", control, "ok", f"{foreign}test {control} ... \nok\n"),
            ("a line break and text between the name and the word", plain, "ok",
             f"campaign disposetest {plain} ... : {foreign}\ncampaign disposeok: {foreign}\n\n"),
            ("an ignored case", ignored, "ignored, needs the fence",
             f"campaign disposetest {ignored} ... : ignored, needs the fence{foreign}\n\n"),
        ):
            with self.subTest(shape=shape):
                code, report = self.ordinary(output=self.written_into(name, pieces, word))
                self.assertEqual((code, report["reason"]), (0, None))
                counts = report["targets"]["kestrike"]
                self.assertEqual((counts["executed"], counts["observed_ignored"], counts["mixed"]),
                                 (len(ORDINARY_RUNNABLE), len(ORDINARY_IGNORED), [name]))
        both = self.written_into(plain, f"campaign disposetest {plain} ... ok\n",
                                 run=self.written_into(control, f"test {control} ... ok{foreign}\n\n"))
        code, report = self.ordinary(output=both)
        self.assertEqual((code, report["reason"]), (0, None))
        self.assertEqual(report["targets"]["kestrike"]["mixed"], sorted([control, plain]))
        code, report = self.ordinary(output=ordinary_run())
        self.assertEqual(code, 0, report)
        self.assertNotIn("mixed", report["targets"]["kestrike"], "a run of whole lines reports none")

    def test_a_mixed_outcome_line_counts_only_with_its_name_its_word_and_its_summary(self):
        """Each rule of `read_mixed` and of the lines `unread_lines` keeps for it refuses a run of its own. The
        name must stand in libtest's write, `test NAME ... `, on a line of its own target. The word must stand
        behind the name and ahead of libtest's next line: an outcome line, another line that holds such a write,
        a summary or a target header. The summary must count the case, so a failed case and a case the run
        filtered out stay uncounted. A case with an outcome that reads is not counted again from a line that
        quotes it."""
        control, plain, second = REQUIRED["tests"][0], UNRELATED[0], UNRELATED[1]
        ignored, last = ORDINARY_IGNORED[0], ORDINARY_IGNORED[-1]
        foreign = "the record is no JSON of the record domain"
        ran, ignores = len(ORDINARY_RUNNABLE), len(ORDINARY_IGNORED)
        short = f"kestrike reports {ran - 1} executed outcomes for a summary of {ran}"
        lost = self.written_into(plain, "")
        whole = summary(ran, 0, ignores)
        for rule, output, reason in (
            ("the name stands outside libtest's write",
             self.written_into(plain, f"campaign dispose{plain} ... : ok{foreign}\n\n"), short),
            ("no ` ...` closes the name", self.written_into(plain, f"campaign disposetest {plain}: ok{foreign}\n\n"), short),
            ("no word stands behind the name, and the next outcome line holds one",
             self.written_into(plain, f"campaign disposetest {plain} ... : {foreign}\n\n"), short),
            ("the word stands ahead of the name",
             self.written_into(plain, f"ok campaign disposetest {plain} ... : {foreign}\n\n"), short),
            ("the word is the other side's",
             self.written_into(plain, f"campaign disposetest {plain} ... : ignored{foreign}\n\n"), short),
            ("an ignored case's word is the other side's",
             self.written_into(ignored, f"campaign disposetest {ignored} ... : ok{foreign}\n\n", "ignored, needs the fence"),
             f"kestrike reports {ignores - 1} ignored outcomes for a summary of {ignores}"),
            ("the word stands behind the next outcome line",
             self.written_into(second, f"test {second} ... ok\ncampaign dispose: ok\n",
                               run=self.written_into(plain, f"campaign disposetest {plain} ... : {foreign}\n")), short),
            ("the word stands in the summary alone",
             self.written_into(last, f"campaign disposetest {last} ... : {foreign}\n", "ignored, needs the fence"),
             f"kestrike reports {ignores - 1} ignored outcomes for a summary of {ignores}"),
            ("the word stands behind the summary",
             self.written_into(last, f"campaign disposetest {last} ... : {foreign}\n", "ignored, needs the fence")
             + "campaign dispose: ignored\n",
             f"kestrike reports {ignores - 1} ignored outcomes for a summary of {ignores}"),
            ("the word stands behind the next line that holds a name",
             self.written_into(second, f"campaign disposetest {second} ... ok\n",
                               run=self.written_into(plain, f"campaign disposetest {plain} ... : {foreign}\n")),
             f"kestrike reports {ran - 2} executed outcomes for a summary of {ran}"),
            ("the word stands under the next target's header",
             f"{lost}campaign disposetest {plain} ... : {foreign}\n{WORKER_HEADER}\ncampaign dispose: ok\n", short),
            ("the line stands under another target's header",
             f"{lost}{WORKER_HEADER}\ncampaign disposetest {plain} ... : ok{foreign}\n", short),
            ("the run filtered the case out",
             self.written_into(plain, f"campaign disposetest {plain} ... ok\n").replace(whole, summary(ran - 1, 0, ignores, 1)),
             f"kestrike executed {ran - 1} of {ran} runnable tests"),
        ):
            with self.subTest(rule=rule):
                code, report = self.ordinary(output=output)
                self.assertEqual((code, report["reason"]), (4, reason))
                self.assertNotIn("mixed", report["targets"]["kestrike"])
        failed = self.written_into(plain, f"campaign disposetest {plain} ... : FAILEDlook {foreign}\n\n")
        failed = failed.replace(whole, summary(ran - 1, 1, ignores))
        code, report = self.ordinary(output=failed, exit_code=101)
        self.assertEqual((code, report["reason"]), (4, "kestrike failed 1 tests"))
        summaries = select_tests.parse_summaries(failed)
        select_tests.read_mixed(failed, summaries, {"kestrike": (set(ORDINARY_RUNNABLE), set(ORDINARY_IGNORED))})
        counted = summaries["kestrike"]
        self.assertEqual((plain in counted["ok"], counted["mixed"], len(counted["ok"])), (False, [], ran - 1),
                         "a failed case whose line holds `ok` is no passed case of the run's summaries")
        quoted = self.written_into(plain, f"campaign dispose: saw test {control} ... ok\ncampaign disposetest {plain} ... ok\n")
        code, report = self.ordinary(output=quoted)
        self.assertEqual((code, report["reason"]), (0, None))
        self.assertEqual(report["targets"]["kestrike"]["mixed"], [plain], "the quoted control read once")
        alone = self.written_into(second, f"{foreign}test {second} ... \nok\n",
                                  run=self.written_into(plain, f"test {plain} ... ok{foreign}\n\n"))
        code, report = self.ordinary(output=alone)
        self.assertEqual((code, report["reason"]), (0, None))
        self.assertEqual(report["targets"]["kestrike"]["mixed"], [second],
                         "a word alone on its line ends the case that started its line and stands behind the next name")

    def test_a_mixed_outcome_line_counts_in_each_cfg_that_reads_no_row(self):
        """The loom cfg keys its cases by module, the miri cfg reads a `should_panic` case's mode suffix behind its
        name, and the many-seeds cfg judges each seed's block apart: each counts a case whose word another writer
        wrote beside. The qemu cfg counts none. A guest console holds the case's own lines and the kernel's
        between a name and its word, so letters there do not show the word, and a console with a kernel line
        written against the word is refused as one that lost the outcome is. The qualified cfg counts none. Its
        rows give a case the lines up to its outcome line, a mixed line bounds no case, and so the lane's run is
        refused as a run with one outcome fewer is."""
        foreign = "the record is no JSON of the record domain"
        ran = [name for name in INVENTORY["loom"]["credit_model"]["tests"] if name not in INVENTORY["loom"]["credit_model"]["ignored"]]
        code, report = self.loom(output=loom_run().replace(f"test {ran[0]} ... ok\n", f"campaign disposetest {ran[0]} ... : ok{foreign}\n\n"))
        self.assertEqual((code, report["reason"]), (0, None))
        self.assertEqual(report["targets"]["credit_model"]["mixed"], [ran[0]])
        panics = next(name for name in INVENTORY["miri"]["tests"] if "nic_tests" in name)
        line = f"test {panics} - should panic ... ok\n"
        self.assertIn(line, self.miri_run())
        code, report = self.miri(output=self.miri_run().replace(line, f"campaign disposetest {panics} - should panic ... ok{foreign}\n\n"))
        self.assertEqual((code, report["reason"]), (0, None))
        self.assertEqual(report["targets"]["kestrike"]["mixed"], [panics])
        kernel = INVENTORY["miri_sweep"]["tests"][0]
        code, report = self.sweep(edit=lambda text: text.replace(f"test {kernel} ... ok\n", f"campaign disposetest {kernel} ... ok\n", 1))
        self.assertEqual((code, report["reason"]), (0, None))
        self.assertEqual(report["targets"]["kestrike"]["executed"], 192)
        code, report = self.sweep(edit=lambda text: text.replace(f"test {kernel} ... ok\n", f"campaign disposetest {kernel} ... \n", 1))
        self.assertEqual((code, report["reason"]), (4, "seed 0: kestrike reports 2 executed outcomes for a summary of 3"))
        code, report = self.qemu(output=self.qemu_output().replace("released\nok\n", "released\n[    4.1] nvme nvme0: shutdownok\n"))
        self.assertEqual((code, report["reason"]), (4, "kestrike reports 0 executed outcomes for a summary of 1"))
        self.assertNotIn("mixed", report["targets"]["kestrike"])
        shallow = select_tests.selection_of(INVENTORY["qualified"]["search"])[0]
        for lane, name, output, reason in (
            ("search", shallow, self.qualified_output("search").replace("\nok\n", "\ncampaign disposeok\n"),
             f"{INVENTORY['qualified']['search']['target']} reports 0 executed outcomes for a summary of 1"),
            ("campaigns", CAMPAIGNS[0], self.qualified_output("campaigns").replace(
                f"test {CAMPAIGNS[0]} ... ok\n", f"campaign disposetest {CAMPAIGNS[0]} ... ok\n"),
             f"sim_worker reports {len(CAMPAIGNS) - 1} executed outcomes for a summary of {len(CAMPAIGNS)}"),
        ):
            with self.subTest(lane=lane):
                self.assertNotEqual(output, self.qualified_output(lane))
                code, report = self.qualified(lane, output=output)
                self.assertEqual((code, report["reason"]), (4, reason))
                self.assertIn(f"tests ['{name}'] did not pass", [text for row in report["rows"] for text in row["reasons"]])
                self.assertNotIn("mixed", next(iter(report["targets"].values())))

    def test_a_line_that_holds_many_names_costs_the_judge_its_length(self):
        """A line another writer wrote can hold `test ` and ` ...` many times, as a case that prints a nested
        run's lines as one does. `named_on` reads each `test ` for the ` ...` within the reach of the longest name
        sought, so the names it yields grow with the line's length and not with the pairs of its `test ` and
        ` ...`. A case whose name stands behind such text is found all the same."""
        plain = UNRELATED[0]
        many = "campaign dispose: " + "saw test nested::case ... ok, " * 400
        text = self.written_into(plain, f"{many}\n{many}test {plain} ... ok\n")
        yielded, original = [], select_tests.named_on

        def counting(*arguments):
            for found in original(*arguments):
                yielded.append(found)
                yield found

        summaries = select_tests.parse_summaries(text)
        with unittest.mock.patch.object(select_tests, "named_on", counting):
            select_tests.read_mixed(text, summaries, {"kestrike": (set(ORDINARY_RUNNABLE), set(ORDINARY_IGNORED))})
        self.assertEqual(summaries["kestrike"]["mixed"], [plain])
        fit = (len(plain) + len(" - should panic ...")) // len(" ...")
        self.assertLessEqual(len(yielded), (2 * many.count("test ") + 1) * fit,
                             "each `test ` yields at most the names that end within the longest name sought")
        code, report = self.ordinary(output=text)
        self.assertEqual((code, report["reason"]), (0, None))
        self.assertEqual(report["targets"]["kestrike"]["mixed"], [plain])

    def test_text_ahead_of_a_listed_name_a_header_or_in_a_summary_refuses_the_run(self):
        """The judge reads a mixed outcome line and no other mixed line. A listing line is one write of libtest, so
        another writer's text can stand ahead of a listed name alone: the listing then names a test the run does
        not execute, or lacks a required control. A target header with text ahead of it is no header, so the
        target's lines count for the target ahead of it, and a summary with text in it is malformed. Each run is
        refused."""
        control, plain = REQUIRED["tests"][0], UNRELATED[0]

        def listed(name):
            return listing(ORDINARY_RUNNABLE + ORDINARY_IGNORED, ORDINARY_HEADER).replace(f"{name}: test\n", f"warning: unused{name}: test\n")

        def judged(*files):
            return self.select("run", "--cfg", "ordinary", "--crate", "kestrike", "--target", "kestrike", *files,
                               "--ignored", self.file("ignored", listing(ORDINARY_IGNORED, ORDINARY_HEADER)), "--exit", "0")

        whole = ("--list", self.file("whole", listing(ORDINARY_RUNNABLE + ORDINARY_IGNORED, ORDINARY_HEADER)))
        for name, code, reason in (
            (plain, 4, f"kestrike executed tests outside the listing ['{plain}']"),
            (control, 1, f"kestrike omits required controls ['{control}']"),
        ):
            with self.subTest(listed=name):
                self.assertEqual(listed(name).count("warning: unused"), 1)
                found, report = judged("--list", self.file("mixed", listed(name)), "--output", self.file("output", ordinary_run()))
                self.assertEqual((found, report["reason"]), (code, reason))
        worker = f"{WORKER_HEADER}\n{outcomes(WORKER_CASES, WORKER_IGNORED)}{summary(len(WORKER_CASES), 0, len(WORKER_IGNORED))}\n"
        both = ["run", "--cfg", "ordinary", "--crate", "kestrike", "--target", "kestrike", "--target", "sim_worker",
                "--list", self.file("l", listing(ORDINARY_RUNNABLE + ORDINARY_IGNORED, ORDINARY_HEADER)
                                    + listing(WORKER_CASES + WORKER_IGNORED, WORKER_HEADER)),
                "--ignored", self.file("i", listing(ORDINARY_IGNORED, ORDINARY_HEADER) + listing(WORKER_IGNORED, WORKER_HEADER)),
                "--exit", "0"]
        code, report = self.select(*both, "--output", self.file("o", ordinary_run() + worker))
        self.assertEqual(code, 0, report)
        code, report = self.select(*both, "--output", self.file("o", ordinary_run() + "campaign dispose" + worker))
        self.assertEqual((code, report["reason"]), (4, "kestrike produced 2 summaries"))
        mixed = ordinary_run().replace("test result: ok. ", "test result: campaign disposeok. ")
        self.assertNotEqual(mixed, ordinary_run())
        code, report = judged(*whole, "--output", self.file("output", mixed))
        self.assertEqual(code, 4, report)
        self.assertIn("malformed summary in kestrike", report["reason"])

    def test_strips_cargo_color_from_every_input(self):
        def colored(text):
            return text.replace("     Running", "\x1b[1m\x1b[92m     Running\x1b[0m").replace("... ok", "... \x1b[32mok\x1b[0m")

        declared = INVENTORY["loom"]["credit_model"]
        code, report = self.select(
            "run", "--cfg", "loom", "--module", "credit_model",
            "--list", self.file("l", colored(listing(declared["tests"], LOOM_HEADER))),
            "--ignored", self.file("i", colored(listing(declared["ignored"], LOOM_HEADER))),
            "--output", self.file("o", colored(loom_run())), "--exit", "0",
        )
        self.assertEqual(code, 0, report)


if __name__ == "__main__":
    unittest.main()
