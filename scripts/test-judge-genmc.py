#!/usr/bin/env python3
"""Check that judge-genmc.py admits only the declared toolchain and credits only complete, matching case results.

The fixtures are synthetic: a toolchain directory with an identity in the
form `verification/genmc/provision.sh` writes, and case outputs in the form
GenMC v0.19.0 prints, including the exit 42 it uses for a safety violation.
"""

import copy
import hashlib
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts/judge-genmc.py"
try:
    EXPECTED = json.loads((ROOT / "verification/genmc/expected.json").read_text())
except (OSError, ValueError) as error:
    raise SystemExit(f"test-judge-genmc: unreadable declaration: {error}") from error
PACKAGE = ROOT / EXPECTED["package"]


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def tree(root):
    digest = hashlib.sha256()
    for path in sorted(p for p in Path(root).rglob("*") if p.is_file() and "target" not in p.relative_to(root).parts):
        digest.update(str(path.relative_to(root)).encode() + b"\0" + sha256(path).encode() + b"\n")
    return digest.hexdigest()


RUSTC_VV = (
    "rustc {release} ({short} 2026-07-26)\nbinary: rustc\ncommit-hash: {commit}\ncommit-date: 2026-07-26\n"
    "host: x86_64-unknown-linux-gnu\nrelease: {release}\nLLVM version: {llvm}\n"
)


def write_rustc(toolchain, **identity):
    """Place a rustc stub under `toolchain/bin` that reports the declared identity and return its path."""
    fields = dict(EXPECTED["rustc"], **identity)
    rustc = Path(toolchain) / "bin/rustc"
    rustc.parent.mkdir(parents=True, exist_ok=True)
    rustc.write_text("#!/usr/bin/env bash\ncat <<'VV'\n" + RUSTC_VV.format(short=fields["commit"][:9], **fields) + "VV\n")
    rustc.chmod(0o755)
    return rustc


def falsifier_line(case="wrap_falsifier", check=0):
    """The line of the `check!` invocation that carries the case's `check`th declared message."""
    declared = EXPECTED["cases"][case]
    source = (PACKAGE / declared["file"]).read_text().splitlines()
    message = next(number for number, text in enumerate(source, 1) if f'c"{declared["checks"][check]}"' in text)
    return next(number for number in range(message, 0, -1) if "check!(" in source[number - 1])


def profile(name):
    return sorted(set(EXPECTED["profiles"]["pr"]) | set(EXPECTED["profiles"][name]))


def load_judge():
    spec = importlib.util.spec_from_file_location("judge_genmc", SCRIPT)
    if spec is None or spec.loader is None:
        raise SystemExit(f"test-judge-genmc: {SCRIPT} cannot be loaded")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


JUDGE = load_judge()
KERNEL = str(Path(EXPECTED["package"]) / "src/grace_kernel.rs")
REGISTER, RELEASE = "crates/kestrike/src/storage/register.rs", "crates/kestrike/src/storage/release.rs"
SEQUENCE, BUCKET = "crates/kestrike/src/index/sequence.rs", "crates/kestrike/src/index/bucket.rs"
SCAN = "crates/kestrike/src/index/scan.rs"
TERMINAL_KERNEL = str(Path(EXPECTED["package"]) / "src/terminal_kernel.rs")
JOIN_KERNEL = str(Path(EXPECTED["package"]) / "src/join_kernel.rs")
JOIN = "crates/kestrike/src/storage/join.rs"
ATTEMPT = "crates/kestrike/src/storage/attempt.rs"
ROW = "crates/kestrike/src/storage/row.rs"
WRITABLE = "crates/kestrike/src/storage/writable.rs"
REMOVE, WORD = "crates/kestrike/src/storage/remove.rs", "crates/kestrike/src/storage/word.rs"
ALLOCATION, SLOT = "crates/kestrike/src/storage/allocation.rs", "crates/kestrike/src/storage/slot.rs"
CUTOFF = str(Path(EXPECTED["package"]) / "src/cutoff_kernel.rs")

# One or more mutants per binding entry: the class of drift, the file, and
# replacements of text that occurs once in it. A mutant of a scoped entry
# keeps the original operation's text in a trailing item of the file, so a
# guard that only looked for the text would accept it; the one file-scoped
# entry keeps its other occurrence, the loom forwarder invocation.
MUTANTS = {
    "claim-load": [("moved", KERNEL, [(
        "    if SLOT.claimed.load(S::CLAIM_LOAD) <= record {\n        SLOT.claimed.fetch_max(record + 1, S::CLAIM_RAISE);\n    }\n",
        "    SLOT.claimed.fetch_max(record + 1, S::CLAIM_RAISE);\n    let _ = SLOT.claimed.load(S::CLAIM_LOAD) <= record;\n")]),
        ("weakened", REGISTER, [("if bound.load(Ordering::SeqCst) <= index {", "if bound.load(Ordering::Acquire) <= index {")])],
    "claim-raise": [
        ("weakened", REGISTER, [("bound.fetch_max(index + 1, Ordering::SeqCst);", "bound.fetch_max(index + 1, Ordering::AcqRel);")]),
        ("weakened", KERNEL, [("    const CLAIM_RAISE: Ordering = Ordering::SeqCst;\n    const BOUND_LOAD",
                               "    const CLAIM_RAISE: Ordering = Ordering::AcqRel;\n    const BOUND_LOAD")]),
    ],
    "claim-before-pin": [("moved", KERNEL, [(
        "    claim(record);\n    check!(\n        pin::<_, S>(&SLOT.era, &SLOT.records[record]).is_ok(),\n        c\"pin refused\"\n    );\n",
        "    check!(\n        pin::<_, S>(&SLOT.era, &SLOT.records[record]).is_ok(),\n        c\"pin refused\"\n    );\n    claim(record);\n")])],
    "pass-bound-load": [("moved", KERNEL, [(
        "    let mut cursor = PassCursor::begin::<_, S>(&SLOT.era);\n    let bound = SLOT.claimed.load(S::BOUND_LOAD);\n",
        "    let bound = SLOT.claimed.load(S::BOUND_LOAD);\n    let mut cursor = PassCursor::begin::<_, S>(&SLOT.era);\n")]),
        ("weakened", "crates/kestrike/src/storage/release.rs", [(
            "eras.claimed_bound.load(Ordering::SeqCst);", "eras.claimed_bound.load(Ordering::Acquire);")])],
    "sequence-first-load": [("weakened", SEQUENCE, [("let value = sequence.load(Ordering::SeqCst);", "let value = sequence.load(Ordering::Acquire);")])],
    "sequence-second-load": [("weakened", SEQUENCE, [("sequence.load(Ordering::SeqCst) == started", "sequence.load(Ordering::Acquire) == started")])],
    "sequence-odd-store": [
        ("missing", SEQUENCE, [(
            "        sequence.store(stable + 1, Ordering::SeqCst);\n        W::fence_release();\n", "        W::fence_release();\n")]),
        ("weakened", SEQUENCE, [("sequence.store(stable + 1, Ordering::SeqCst);", "sequence.store(stable + 1, Ordering::Release);")]),
    ],
    "sequence-odd-fence": [
        ("moved", SEQUENCE, [(
            "        sequence.store(stable + 1, Ordering::SeqCst);\n        W::fence_release();\n",
            "        W::fence_release();\n        sequence.store(stable + 1, Ordering::SeqCst);\n")]),
        ("missing", SEQUENCE, [(
            "        sequence.store(stable + 1, Ordering::SeqCst);\n        W::fence_release();\n",
            "        sequence.store(stable + 1, Ordering::SeqCst);\n        /* outer /* inner */ W::fence_release(); */\n")]),
        ("missing", SEQUENCE, [(
            "        sequence.store(stable + 1, Ordering::SeqCst);\n        W::fence_release();\n",
            "        sequence.store(stable + 1, Ordering::SeqCst);\n        let _ = \"W::fence_release();\";\n")]),
        ("missing", SEQUENCE, [(
            "        sequence.store(stable + 1, Ordering::SeqCst);\n        W::fence_release();\n",
            "        sequence.store(stable + 1, Ordering::SeqCst);\n        let _ = r#\"\" W::fence_release();\"#;\n")]),
    ],
    "sequence-fence-release": [("weakened", SEQUENCE, [("$fence(Ordering::Release);", "$fence(Ordering::Relaxed);")])],
    "sequence-forward-load": [("masked", SEQUENCE, [("Self::load(self, order)", "Self::load(self, Ordering::Relaxed)")])],
    "sequence-forward-store": [("masked", SEQUENCE, [("Self::store(self, value, order);", "Self::store(self, value, Ordering::Relaxed);")])],
    "sequence-fence-function": [("masked", SEQUENCE, [(
        "forward_seq_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);",
        "forward_seq_word!(std::sync::atomic::AtomicU64, std::sync::atomic::compiler_fence);")])],
    "sequence-commit": [("weakened", SEQUENCE, [("self.sequence.store(committed, Ordering::SeqCst);", "self.sequence.store(committed, Ordering::Release);")])],
    "sequence-terminal-store": [("duplicated", SEQUENCE, [(
        "    sequence.store(TERMINAL, Ordering::SeqCst);\n    W::fence_release();\n",
        "    sequence.store(TERMINAL, Ordering::SeqCst);\n    W::fence_release();\n    sequence.store(TERMINAL, Ordering::SeqCst);\n")]),
        ("weakened", SEQUENCE, [("sequence.store(TERMINAL, Ordering::SeqCst);", "sequence.store(TERMINAL, Ordering::Release);")])],
    "sequence-terminal-fence": [("missing", SEQUENCE, [(
        "    sequence.store(TERMINAL, Ordering::SeqCst);\n    W::fence_release();\n", "    sequence.store(TERMINAL, Ordering::SeqCst);\n")])],
    "bucket-control-load": [("moved", TERMINAL_KERNEL, [(
        "    let copy = FIELD.load(Ordering::SeqCst);\n    if copy == NEW {\n        OBSERVED.store(true, Ordering::SeqCst);\n    }\n    if still(&SEQUENCE, started) {\n",
        "    if still(&SEQUENCE, started) {\n        let copy = FIELD.load(Ordering::SeqCst);\n")]), ("weakened", SCAN, [("self.control.load(Ordering::SeqCst)", "self.control.load(Ordering::Acquire)")])],
    "bucket-next-load": [("weakened", SCAN, [("self.next.load(Ordering::SeqCst)", "self.next.load(Ordering::Relaxed)")])],
    "bucket-identity-load": [("weakened", SCAN, [("self.pairs[pair].word.load(Ordering::SeqCst)", "self.pairs[pair].word.load(Ordering::Acquire)")])],
    "bucket-bare-pair-store": [("weakened", BUCKET, [(
        "            .store(Identity::new(tag, id).pack(), Ordering::Relaxed);\n        self.control\n            .store(control_with(control, pair, tag), Ordering::Relaxed);\n    }\n\n    /// Stores the overflow link",
        "            .store(Identity::new(tag, id).pack(), Ordering::Release);\n        self.control\n            .store(control_with(control, pair, tag), Ordering::Relaxed);\n    }\n\n    /// Stores the overflow link")])],
    "bucket-bare-control-store": [("masked", BUCKET, [(
        "            .store(control_with(control, pair, tag), Ordering::Relaxed);\n    }\n\n    /// Stores the overflow link",
        "            .store(control_without(control, pair), Ordering::Relaxed);\n    }\n\n    /// Stores the overflow link")])],
    "retire-stamp": [("weakened", KERNEL, [("self.fingerprint.store(era, Ordering::Release);", "self.fingerprint.store(era, Ordering::Relaxed);")])],
    "retire-stamp-before-park": [("moved", KERNEL, [(
        "    SLOT.record.stamp(stamp.retire_era);\n    check!(\n        park_word(&SLOT.record.ident, 1, ANCHORED),\n        c\"the retirement park failed\"\n    );\n",
        "    check!(\n        park_word(&SLOT.record.ident, 1, ANCHORED),\n        c\"the retirement park failed\"\n    );\n    SLOT.record.stamp(stamp.retire_era);\n")])],
    "anchored-park-load": [("duplicated", KERNEL, [(
        "    let mut current = slot_word.load(Ordering::Relaxed);\n    while let Some(next) = word::parked",
        "    let mut current = slot_word.load(Ordering::Relaxed);\n    current = slot_word.load(Ordering::Relaxed);\n    while let Some(next) = word::parked")])],
    "anchored-park": [("weakened", KERNEL, [(
        "slot_word.compare_exchange(current, next, Ordering::AcqRel, Ordering::Relaxed)",
        "slot_word.compare_exchange(current, next, Ordering::Release, Ordering::Relaxed)")])],
    "anchored-retire-update": [
        ("weakened", ALLOCATION, [("ident.try_update(Ordering::AcqRel, Ordering::Relaxed, |current| {",
                                   "ident.try_update(Ordering::Release, Ordering::Relaxed, |current| {")]),
        ("masked", ALLOCATION, [("                Some((current | set) ^ departure)\n", "                Some(current | set)\n")]),
    ],
    "bucket-pair-publish": [("lost",  "crates/kestrike/src/storage/publish.rs", [(
        "        None => hold.buckets[place.bucket].publish_pair(place.pair, place.control, route.tag(), id),\n",
        "        None => {}\n")])],
    "bucket-link-publish": [("missing", "crates/kestrike/src/storage/publish.rs", [(
        "        hold.buckets[popped.tail].link(popped.link);\n", "")])],
    "install-stores-inside-bracket": [("moved", "crates/kestrike/src/storage/publication.rs", [(
        "            store(&tables.hold, &route, id, &placement);\n            custody.advance(phase::STORED);\n"
        "            cut(Cut::MidStores);\n            let sequence = commit(control, busy, &placement);\n",
        "            custody.advance(phase::STORED);\n            cut(Cut::MidStores);\n"
        "            let sequence = commit(control, busy, &placement);\n            store(&tables.hold, &route, id, &placement);\n")])],
    "removal-clear-inside-bracket": [
        ("unanchored", REMOVE, [
            ("        record.clear_pair(found.place.pair, found.place.control);\n", ""),
            ("    let sequence = busy.map_or(TERMINAL, Busy::commit);\n    probe::event(Event::Committed { sequence });\n    Ok(Cleared {",
             "    let sequence = busy.map_or(TERMINAL, Busy::commit);\n    probe::event(Event::Committed { sequence });\n"
             "    if let Some(found) = &found {\n        hold.buckets[found.place.bucket].clear_pair(found.place.pair, found.place.control);\n"
              "        let record = &hold.buckets[found.place.bucket];\n        record.clear_pair(found.place.pair, found.place.control);\n    }\n    Ok(Cleared {")]),
        ("unanchored", REMOVE, [
            ("    let sequence = busy.map_or(TERMINAL, Busy::commit);\n    probe::event(Event::Committed { sequence });\n    Ok(Cleared {",
             "    Ok(Cleared {"),
            ("    if let Some(found) = found {\n        let record = &hold.buckets[found.place.bucket];\n",
             "    let sequence = busy.map_or(TERMINAL, Busy::commit);\n    probe::event(Event::Committed { sequence });\n"
             "    if let Some(found) = found {\n        let record = &hold.buckets[found.place.bucket];\n")]),
    ],
    "removal-carry-link-inside-bracket": [("moved", REMOVE, [
        ("            hold.buckets[prev].link(OverflowLink::from_raw(carried));\n            record.link(OverflowLink::NONE);\n",
         "            record.link(OverflowLink::NONE);\n"),
        ("    let busy = sequence.map(|stable| Busy::begin(&control.sequence, stable));\n",
         "    if let Some((prev, _, carried)) = recycle {\n        hold.buckets[prev].link(OverflowLink::from_raw(carried));\n    }\n"
         "    let busy = sequence.map(|stable| Busy::begin(&control.sequence, stable));\n")])],
    "removal-forget-link-inside-bracket": [("moved", REMOVE, [
        ("            record.link(OverflowLink::NONE);\n            hold.stack[top] = overflow;\n",
         "            hold.stack[top] = overflow;\n"),
        ("        let record = &hold.buckets[found.place.bucket];\n        record.clear_pair(found.place.pair, found.place.control);\n"
         "        if let Some((prev, overflow, carried)) = recycle {\n",
         "        let record = &hold.buckets[found.place.bucket];\n        record.link(OverflowLink::NONE);\n"
         "        record.clear_pair(found.place.pair, found.place.control);\n        if let Some((prev, overflow, carried)) = recycle {\n")])],
    "claim-link-inside-bracket": [("moved", "crates/kestrike/src/storage/place_claim.rs", [(
        "        tables.hold.buckets[popped.tail].link(popped.link);\n        busy.commit();\n",
        "        busy.commit();\n        tables.hold.buckets[popped.tail].link(popped.link);\n")])],
    "entry-cutoff-load": [
        ("moved", REGISTER, [(
            "        let record = self.record();\n        grace::pin::<_, Sequential>(",
            "        let record = self.record();\n        let _ = self.storage.closed().load(Ordering::SeqCst);\n"
            "        grace::pin::<_, Sequential>("), (
            "        probe::note(Primitive::Load);\n        if self.storage.closed().load(Ordering::SeqCst) {\n            grace::unpin(&record.pin);",
            "        probe::note(Primitive::Load);\n        if false {\n            grace::unpin(&record.pin);")]),
        ("moved", CUTOFF, [(
        "    check!(pin::<_, Sequential>(&ERA, &PIN).is_ok(), c\"pin refused\");\n    if CLOSED.load(Ordering::SeqCst) {\n",
        "    let closed = CLOSED.load(Ordering::SeqCst);\n    check!(pin::<_, Sequential>(&ERA, &PIN).is_ok(), c\"pin refused\");\n    if closed {\n")]),
        ("weakened", REGISTER, [("if self.storage.closed().load(Ordering::SeqCst) {", "if self.storage.closed().load(Ordering::Acquire) {")]),
    ],
    "close-store": [("weakened", CUTOFF, [("CLOSED.store(true, Ordering::SeqCst);", "CLOSED.store(true, Ordering::Release);")])],
    "scan-cutoff-load": [("weakened", "crates/kestrike/src/storage/reserve.rs", [(
        "self.is_live() && self.closed().load(std::sync::atomic::Ordering::SeqCst)",
        "self.is_live() && self.closed().load(std::sync::atomic::Ordering::Acquire)")])],
    "terminal-removal-fence": [
        ("missing", TERMINAL_KERNEL, [("    #[cfg(fence = \"own\")]\n    std::sync::atomic::fence(Ordering::Release);\n", "")]),
        ("weakened", "crates/kestrike/src/storage/remove.rs", [(
            "        fence(Ordering::Release);\n    }\n    if joint.is_some() {",
            "        fence(Ordering::Relaxed);\n    }\n    if joint.is_some() {")]),
    ],
    "terminal-bare-store": [
        ("weakened", TERMINAL_KERNEL, [("FIELD.store(NEW, Ordering::Relaxed);", "FIELD.store(NEW, Ordering::Release);")]),
        ("weakened", BUCKET, [(
            ".store(control_without(control, pair), Ordering::Relaxed);\n    }\n\n    /// Writes raw words",
            ".store(control_without(control, pair), Ordering::Release);\n    }\n\n    /// Writes raw words")]),
    ],
    "join-record-failure": [
        ("masked", WRITABLE, [("self.record.row.record_failure(failure);", "self.record.row.record_failure(FillFailure::Closed);")]),
        ("moved", JOIN_KERNEL, [(
            "    ROW.record_failure(FAILURE);\n    #[cfg(not(seam = \"relaxeddepart\"))]\n    let departed = fill::depart(&STATE, ORIGINAL);\n",
            "    #[cfg(not(seam = \"relaxeddepart\"))]\n    let departed = fill::depart(&STATE, ORIGINAL);\n    ROW.record_failure(FAILURE);\n")]),
    ],
    "join-refusal-failure": [
        ("masked", "crates/kestrike/src/storage/publication.rs", [("record.row.record_failure(failure);", "record.row.record_failure(FillFailure::Closed);")]),
    ],
    "join-follower-observe": [
        ("masked", JOIN, [("fill::observe(self.state, self.serial.get() + 1)", "fill::observe(self.state, self.serial.get() + 2)")]),
        ("missing", JOIN_KERNEL, [("    let record = fill::observe(&STATE, 2);\n", "    let record = fill::decode(STATE.load(Ordering::Acquire), 2);\n")]),
    ],
    "join-follower-terminal": [
        ("duplicated", JOIN_KERNEL, [("                let terminal = ROW.terminal();", "                let _ = ROW.terminal();\n                let terminal = ROW.terminal();")]),
    ],
    "join-detach": [
        ("missing", JOIN, [("let previous = self.row.detach();", "let previous = 1;")]),
        ("moved", JOIN_KERNEL, [("    #[cfg(not(seam = \"relaxedobserve\"))]\n    let record = fill::observe(&STATE, 2);\n",
                                 "    #[cfg(not(seam = \"earlydetach\"))]\n    ROW.detach();\n    #[cfg(not(seam = \"relaxedobserve\"))]\n    let record = fill::observe(&STATE, 2);\n"),
                                ("    }\n    #[cfg(not(seam = \"earlydetach\"))]\n    ROW.detach();\n}\n", "    }\n}\n")]),
    ],
    "join-service-observe": [
        ("duplicated", JOIN_KERNEL, [("    let departed = matches!(\n        fill::observe(&STATE, NEXT),", "    let _ = fill::observe(&STATE, NEXT);\n    let departed = matches!(\n        fill::observe(&STATE, NEXT),")]),
    ],
    "join-service-observers": [
        ("missing", JOIN_KERNEL, [("let free = departed && ROW.observers() == 0;", "let free = departed;")]),
    ],
    "join-detach-release": [
        ("weakened", ROW, [("self.observers.fetch_sub(1, Ordering::Release)", "self.observers.fetch_sub(1, Ordering::Relaxed)")]),
    ],
    "join-observers-acquire": [
        ("weakened", ROW, [("self.observers.load(Ordering::Acquire)", "self.observers.load(Ordering::Relaxed)")]),
    ],
    "join-regrant-reset": [
        ("missing", ATTEMPT, [(
            "    row.reset().map_err(|_| BeginError::Corrupt)?;\n    probe::note(Primitive::Store);\n",
            "    probe::note(Primitive::Store);\n")]),
    ],
    "retain-current-load": [("weakened", KERNEL, [("SLOT.record.ident.load(Ordering::Acquire),\n                1",
                                                   "SLOT.record.ident.load(Ordering::Relaxed),\n                1")])],
    "publication-anchor": [("weakened", KERNEL, [("self.ident.fetch_add(REF, Ordering::Release);", "self.ident.fetch_add(REF, Ordering::Relaxed);")])],
    "publication-install": [("weakened", WORD, [(
        "slot_word.compare_exchange(current, next, Ordering::Release, Ordering::Relaxed)",
        "slot_word.compare_exchange(current, next, Ordering::Relaxed, Ordering::Relaxed)")])],
    "reuse-from-count": [("masked", KERNEL, [("released_to.unwrap_or(word::refs(sighted))",
                                              "released_to.unwrap_or(word::refs(SLOT.record.ident.load(Ordering::Acquire)))")])],
    "retain-exchange": [("weakened", KERNEL, [(
        "slot_word.compare_exchange(current, next, Ordering::Relaxed, Ordering::Relaxed)",
        "slot_word.compare_exchange(current, next, Ordering::Acquire, Ordering::Relaxed)")])],
    "right-release": [("weakened", KERNEL, [("SLOT.record.ident.fetch_sub(REF, Ordering::Release);",
                                             "SLOT.record.ident.fetch_sub(REF, Ordering::Relaxed);")])],
    "state-flip": [
        ("weakened", WORD, [("slot_word.fetch_xor(from.bits() ^ to.bits() ^ policy, Ordering::Relaxed)",
                             "slot_word.fetch_xor(from.bits() ^ to.bits() ^ policy, Ordering::Release)")]),
        ("masked", WORD, [("slot_word.fetch_xor(from.bits() ^ to.bits() ^ policy, Ordering::Relaxed)",
                           "slot_word.fetch_xor(from.bits() ^ to.bits(), Ordering::Relaxed)")]),
    ],
    "state-flip-bind": [("masked", ALLOCATION, [(
        "word::move_state(ident, SlotState::Filling, SlotState::Resident, linked)",
        "word::move_state(ident, SlotState::Filling, SlotState::Retired, linked)")])],
    "bind-fingerprint-store": [
        ("weakened", KERNEL, [("self.fingerprint.store(!KEY_HASH, Ordering::Relaxed);", "self.fingerprint.store(!KEY_HASH, Ordering::Release);")]),
        ("weakened", SLOT, [("self.fingerprint.store(fingerprint, Ordering::Relaxed);", "self.fingerprint.store(fingerprint, Ordering::Release);")]),
        ("moved", KERNEL, [(
            "        self.fingerprint.store(!KEY_HASH, Ordering::Relaxed);\n        self.ident.fetch_xor(\n"
            "            SlotState::Filling.bits() ^ SlotState::Resident.bits(),\n            Ordering::Relaxed,\n        );\n",
            "        self.ident.fetch_xor(\n            SlotState::Filling.bits() ^ SlotState::Resident.bits(),\n            Ordering::Relaxed,\n        );\n"
            "        self.fingerprint.store(!KEY_HASH, Ordering::Relaxed);\n")]),
    ],
    "bind-fingerprint": [("moved", ALLOCATION, [(
        "        record.set_fingerprint(fingerprint);\n        let expires_at_s = deadline_seconds(expires_at_ticks);\n",
        "        let expires_at_s = deadline_seconds(expires_at_ticks);\n"),
        ("        tables.queue().link_with(slot, bind);\n",
         "        tables.queue().link_with(slot, bind);\n        record.set_fingerprint(fingerprint);\n")])],
    "anchored-sighting": [("weakened", KERNEL, [(
        "let sighted = SLOT.record.ident.load(Ordering::Acquire);",
        "let sighted = SLOT.record.ident.load(Ordering::Relaxed);")])],
    "retire-era-read": [("moved", KERNEL, [
        ("    let sighted = SLOT.record.ident.load(Ordering::Acquire);\n",
         "    let era = SLOT.record.fingerprint.load(Ordering::Relaxed);\n"
         "    let sighted = SLOT.record.ident.load(Ordering::Acquire);\n"),
        ("releasable(SLOT.record.fingerprint.load(Ordering::Relaxed), certified)", "releasable(era, certified)")])],
    "anchor-release": [("weakened", RELEASE, [(
        "            Ordering::AcqRel,\n            Ordering::Relaxed,\n        ) {\n            Ok(_) => break,",
        "            Ordering::Release,\n            Ordering::Relaxed,\n        ) {\n            Ok(_) => break,")])],
    "reserve-return-clear": [
        ("masked", "crates/kestrike/src/storage/reserve.rs", [("!(FLAGS | VISITED | STATE | POLICY | MARKER),\n        Ordering::Relaxed,",
                                                                "!(FLAGS | VISITED | STATE | POLICY),\n        Ordering::Relaxed,")]),
        ("masked", KERNEL, [("slot_word.fetch_and(\n        !(FLAGS | VISITED | STATE | POLICY | MARKER),",
                             "slot_word.fetch_and(\n        !(FLAGS | VISITED | STATE | POLICY),")]),
        ("missing", KERNEL, [("slot_word.fetch_and(\n        !(FLAGS | VISITED | STATE | POLICY | MARKER),\n        Ordering::Relaxed,\n    )",
                              "slot_word.swap(INCARNATION & 1, Ordering::Relaxed)")]),
        ("missing", KERNEL, [("    let previous = slot_word.fetch_and(\n        !(FLAGS | VISITED | STATE | POLICY | MARKER),\n        Ordering::Relaxed,\n    );\n",
                              "    // slot_word.fetch_and(!(FLAGS | VISITED | STATE | POLICY | MARKER), Ordering::Relaxed);\n"
                              "    /* slot_word.fetch_and(!(FLAGS | VISITED | STATE | POLICY | MARKER), Ordering::Relaxed); */\n"
                              "    let previous = slot_word.swap(1, Ordering::Relaxed);\n")]),
    ],
    "reserve-next-claim": [
        ("weakened", KERNEL, [("                Ordering::Release,\n                Ordering::Relaxed,\n            )\n            .is_ok(),",
                               "                Ordering::Relaxed,\n                Ordering::Relaxed,\n            )\n            .is_ok(),")]),
        ("masked", KERNEL, [("                u64::from(incarnation - 1),\n", "                free,\n")]),
    ],
}


SYMPTOM = {"lost": " appears 1 times in ", "moved": "operation no longer comes", "missing": " appears 0 times in ", "duplicated": " appears 2 times in ",
           "masked": "operands are", "weakened": "orderings are", "unanchored": " appears 0 times in its scope"}


def read_repo(path):
    return (ROOT / path).read_text()


def mutated(path, replacements, keep=True):
    """The file at `path` with each replacement applied once and, when `keep`, the replaced text appended in a
    trailing item. A file-scoped entry passes `keep=False`, since the trailer would add an occurrence inside its
    scope."""
    text = read_repo(path)
    for old, new in replacements:
        if text.count(old) != 1:
            raise AssertionError(f"{old!r} occurs {text.count(old)} times in {path}")
        text = text.replace(old, new)
    return text + ("\nfn kept_elsewhere() {\n" + "".join(old for old, _ in replacements) + "\n}\n" if keep else "")


def graph_of(text):
    """The error graph GenMC writes for `text`: one node per printed event, the ERROR event marked."""
    nodes = []
    for thread, event, label in re.findall(r"^\s*\((\d+), (\d+)\): (.*)$", text, re.M):
        if label.startswith("ERROR "):
            label = f'ERROR <FONT COLOR="gray"> {label[len("ERROR "):]}</FONT>'
        nodes.append(f'\t"({thread}, {event})" [label=<{label}>, tooltip="({thread}, {event})"]')
    return "strict digraph {\n" + "\n".join(nodes) + "\n}\n"


def positive(executions=3):
    return "\n".join([
        "GenMC v0.19.0 (LLVM 22.1.8)", "*** Compilation complete.", "*** Transformation complete.",
        "*** Verification complete.", "No errors were detected.",
        f"Number of complete executions explored: {executions}", "Total wall-clock time: 0.49s", "",
    ])


def violation(line=None, file=None, case="wrap_falsifier"):
    line = falsifier_line(case) if line is None else line
    file = Path(EXPECTED["cases"][case]["file"]).name if file is None else file
    return "\n".join([
        "GenMC v0.19.0 (LLVM 22.1.8)", "*** Compilation complete.", "*** Transformation complete.",
        "Error: Safety violation!", "Event (0, 4) in graph:", "<-1, 0>:", f"\t(0, 4): ERROR {file}:{line}",
        "*** Verification unsuccesful.", "Number of complete executions explored: 0", "Total wall-clock time: 0.44s", "",
    ])


LSE_CONFIG = '{"target":{"cfg(target_arch = \\"aarch64\\")":{"rustdocflags":["-C","target-feature=+lse"],"rustflags":["-C","target-feature=+lse"]}}}\n'


def lse_target_variants(config=LSE_CONFIG):
    """Each altered form of the admitted `target` table of `config`, a captured `cargo config get` output, and the
    admitted table beside or under another shaping table, with the entry the judge refuses for it."""
    key = 'cfg(target_arch = "aarch64")'
    admitted = json.loads(config)["target"]

    def altered(change):
        target = copy.deepcopy(admitted)
        change(target)
        return {"target": target}, "target"
    return [
        ("a second target key", *altered(lambda t: t.update({"x86_64-unknown-linux-gnu": {"rustflags": ["-C", "target-feature=+lse"]}}))),
        ("a linker", *altered(lambda t: t[key].update({"linker": "/usr/bin/ld"}))),
        ("a changed flag", *altered(lambda t: t[key].update({"rustflags": ["-C", "target-feature=+lse,+rcpc"]}))),
        ("a changed rustdoc flag", *altered(lambda t: t[key].update({"rustdocflags": ["-C", "target-feature=+lse,+rcpc"]}))),
        ("an added flag", *altered(lambda t: t[key]["rustdocflags"].extend(["-C", "opt-level=3"]))),
        ("an added rustc flag", *altered(lambda t: t[key]["rustflags"].extend(["-C", "opt-level=3"]))),
        ("target-cpu", *altered(lambda t: t[key].update({"rustflags": ["-C", "target-cpu=neoverse-v2"]}))),
        ("rustflags missing", *altered(lambda t: t[key].pop("rustflags"))),
        ("rustdocflags missing", *altered(lambda t: t[key].pop("rustdocflags"))),
        ("the admitted value under another key", {"target": {"cfg(all())": admitted[key]}}, "target"),
        ("the admitted value under two keys", {"target": {**admitted, "cfg(all())": admitted[key]}}, "target"),
        ("a reversed flag list", *altered(lambda t: t[key]["rustflags"].reverse())),
        ("beside a profile", {"target": admitted, "profile": {"dev": {"opt-level": 3}}}, "profile"),
        ("beside a debug-assertions profile", {"target": admitted, "profile": {"dev": {"debug-assertions": False}}}, "profile"),
        ("beside a build flag", {"target": admitted, "build": {"rustflags": ["--cfg", "loom"]}}, "build.rustflags"),
        ("beside an env entry", {"target": admitted, "env": {"RUSTFLAGS": "--cfg loom"}}, "env.RUSTFLAGS"),
        ("the admitted value under unstable", {"unstable": admitted}, "unstable"),
    ]


class JudgeGenmc(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-genmc-")
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.toolchain = base / "toolchain"
        (self.toolchain / "build/bin").mkdir(parents=True)
        self.binary = self.toolchain / "build/bin/genmc"
        self.binary.write_text("genmc\n")
        self.std = self.toolchain / "genmc-std"
        (self.std / "src").mkdir(parents=True)
        (self.std / "src/lib.rs").write_text("pub use std::*;\n")
        self.library = base / "lib64/libLLVM.so.22.1"
        self.library.parent.mkdir()
        self.library.write_bytes(b"libLLVM 22.1.8-1131\n")
        bin_dir = base / "bin"
        bin_dir.mkdir()
        (bin_dir / "ldd").write_text(
            "#!/usr/bin/env bash\n"
            "printf '\\tlinux-vdso.so.1 (0x00007fff)\\n\\tlibLLVM.so.22.1 => %s (0x00007f00)\\n' \"$STUB_LDD_LIBLLVM\"\n"
        )
        (bin_dir / "ldd").chmod(0o755)
        self.env = dict(os.environ, PATH=f"{bin_dir}:{os.environ['PATH']}", STUB_LDD_LIBLLVM=str(self.library))
        self.sysroot = base / "rust/toolchains/nightly-2026-07-27-x86_64-unknown-linux-gnu"
        self.rustc = write_rustc(self.sysroot)
        self.identity = {
            "upstream": EXPECTED["upstream"], "llvm": EXPECTED["llvm"], "clang": "clang version 22.1.8",
            "rustc": dict(EXPECTED["rustc"], name="nightly-2026-07-27", toolchain=str(self.sysroot), sha256=sha256(self.rustc)),
            "cxx": "g++ (GCC) 14.2.1 20250110 (Red Hat 14.2.1-7)",
            "patches": {path.name: sha256(path) for path in sorted((ROOT / "verification/genmc/patches").glob("*.patch"))},
            "recipe": sha256(ROOT / "verification/genmc/provision.sh"),
            "binary": {"path": str(self.binary), "sha256": sha256(self.binary)},
            "libllvm": {"path": str(self.library), "sha256": sha256(self.library)},
            "genmc_std": {"path": str(self.std), "tree": tree(self.std)},
        }
        self.write_toolchain()
        self.evidence = base / "evidence"
        self.evidence.mkdir()

    def write_toolchain(self):
        (self.toolchain / "identity.json").write_text(json.dumps(self.identity))

    def run_script(self, *args):
        return subprocess.run([sys.executable, str(SCRIPT), *args], capture_output=True, text=True, check=False, env=self.env)

    def admit(self):
        return self.run_script("identity", "--toolchain", str(self.toolchain), "--evidence", str(self.evidence))

    def manifest(self, name):
        return str(ROOT / Path(EXPECTED["package"]).parent / f"run-{name}" / "Cargo.toml")

    def lane_env(self, name):
        return {"CASE": name, "RUSTUP_TOOLCHAIN": "nightly-2026-07-27", "RUSTC": str(self.rustc),
                "RUSTC_WRAPPER": "", "RUSTC_WORKSPACE_WRAPPER": ""}

    def write_runs(self, outputs=None, exits=None, argvs=None, envs=None, graphs=True, intrinsics=None, cases="pr", config="{}\n"):
        if config is not None:
            (self.evidence / "cargo-config.json").write_text(config)
        for name in profile(cases):
            declared = EXPECTED["cases"][name]
            text = (outputs or {}).get(name, positive() if declared["expect"] == "positive" else violation(case=name))
            code = (exits or {}).get(name, 0 if declared["expect"] == "positive" else 42)
            argv = (argvs or {}).get(name, [str(self.binary), *EXPECTED["options"],
                                            f"--dump-error-graph={self.evidence / f'genmc-{name}.dot'}", self.manifest(name)])
            called = (intrinsics or {}).get(name, declared.get("intrinsics"))
            if called is not None:
                (self.evidence / f"genmc-{name}.intrinsics").write_text("\n".join(called) + "\n")
            env = (envs or {}).get(name, self.lane_env(name))
            (self.evidence / f"genmc-{name}.txt").write_text(text)
            (self.evidence / f"genmc-{name}.exit").write_text(f"{code}\n")
            (self.evidence / f"genmc-{name}.argv").write_text("\n".join(argv) + "\n")
            (self.evidence / f"genmc-{name}.env").write_text("".join(f"{k}={v}\n" for k, v in env.items()))
            if graphs and declared["expect"] == "violation":
                (self.evidence / f"genmc-{name}.dot").write_text(graph_of(text))

    def judge(self, cases="pr"):
        result = self.run_script("judge", "--profile", cases, "--toolchain", str(self.toolchain), "--evidence", str(self.evidence), "--revision", "0" * 40)
        try:
            report = json.loads((self.evidence / "report.json").read_text())
            receipt = json.loads((self.evidence / "receipt.json").read_text())
        except (OSError, ValueError) as error:
            self.fail(f"the judge wrote no report: {error} {result.stderr}")
        self.assertEqual(result.returncode, report["code"], report)
        return report, receipt

    def test_the_declared_toolchain_is_admitted_and_each_drift_is_refused(self):
        result = self.admit()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"- GenMC {EXPECTED['upstream']}; genmc sha256 {sha256(self.binary)}", (self.evidence / "pins.txt").read_text())
        original = copy.deepcopy(self.identity)
        drifts = [
            (lambda i: i.update(upstream="0" * 40), "builds GenMC"),
            (lambda i: i.update(llvm="23.1.0"), "links LLVM"),
            (lambda i: i["rustc"].update(commit="f" * 40), "rustc"),
            (lambda i: i["patches"].pop(next(iter(i["patches"]))), "patches other than the committed ones"),
            (lambda i: i["patches"].update({next(iter(i["patches"])): "e" * 64}), "patches other than the committed ones"),
            (lambda i: i.update(recipe="d" * 64), "another revision of provision.sh"),
            (lambda i: i["binary"].update(sha256="c" * 64), "genmc binary changed"),
            (lambda i: i["genmc_std"].update(tree="b" * 64), "genmc-std changed"),
            (lambda i: i.pop("libllvm"), "the toolchain record names no path for libllvm"),
            (lambda i: i["libllvm"].update(sha256="a" * 64), "libLLVM genmc loads changed"),
            (lambda i: i["rustc"].update(sha256="9" * 64), "rustc binary changed"),
            (lambda i: i["rustc"].pop("sha256"), "the toolchain record holds no SHA-256 sha256 for rustc"),
            (lambda i: i["rustc"].update(toolchain=str(self.sysroot / "elsewhere")), "rustc binary changed"),
        ]
        for edit, reason in drifts:
            with self.subTest(reason=reason):
                self.identity = copy.deepcopy(original)
                edit(self.identity)
                self.write_toolchain()
                result = self.admit()
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn(reason, result.stderr)

    def test_a_shared_llvm_replaced_after_the_build_is_refused(self):
        # The recorded version string names the build's LLVM; the library
        # digest names the code genmc loads now.
        self.assertEqual(self.admit().returncode, 0)
        self.library.write_bytes(b"libLLVM 22.1.9-1200\n")
        result = self.admit()
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("libLLVM genmc loads changed", result.stderr)

    def test_a_rustc_that_reports_another_identity_is_refused(self):
        self.assertEqual(self.admit().returncode, 0)
        for identity, reason in (({"commit": "f" * 40}, "f" * 40), ({"llvm": "23.1.0"}, "23.1.0"), ({"release": "1.98.0"}, "1.98.0")):
            with self.subTest(identity=identity):
                write_rustc(self.sysroot, **identity)
                self.identity["rustc"]["sha256"] = sha256(self.rustc)
                self.write_toolchain()
                result = self.admit()
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn("rustc now reports", result.stderr)
                self.assertIn(reason, result.stderr)
        self.rustc.write_text("#!/usr/bin/env bash\nexit 1\n")
        self.identity["rustc"]["sha256"] = sha256(self.rustc)
        self.write_toolchain()
        result = self.admit()
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("rustc -vV failed", result.stderr)

    def test_a_libllvm_bound_elsewhere_at_run_time_is_refused(self):
        other = Path(self.temp.name) / "elsewhere/libLLVM.so.22.1"
        other.parent.mkdir()
        other.write_bytes(self.library.read_bytes())
        self.assertEqual(self.admit().returncode, 0)
        self.env["STUB_LDD_LIBLLVM"] = str(other)
        result = self.admit()
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn(f"genmc now loads {other}", result.stderr)
        self.env["STUB_LDD_LIBLLVM"] = ""
        result = self.admit()
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("loads no libLLVM", result.stderr)

    def test_each_case_agrees_with_the_litmus_tests_it_names(self):
        litmus = json.loads((ROOT / "verification/rc11/expected.json").read_text())["tests"]
        for name, case in EXPECTED["cases"].items():
            named = name.startswith(("grace", "cutoff-", "terminal-")) or (name.startswith("credit-") and not name.endswith("-empty")) \
                or (name.startswith("join-") and name not in ("join-earlydetach", "join-ignoresobservers"))
            self.assertEqual(bool(case["litmus"]), named, name)
            outcomes = {litmus[test]["outcome"] for test in case.get("litmus", [])}
            if named:
                self.assertEqual(outcomes, {"Never"} if case["expect"] == "positive" else {"Sometimes"}, name)
        composite = {"fenced": "G10-composite-all-fences", "weakretire": "G11-composite-retire-fence-dropped",
                     "weakcertify": "G12-composite-certify-fence-dropped", "readeralone": "G13-composite-reader-fences-alone"}
        for readers in ("1", "2"):
            for strength, test in composite.items():
                self.assertIn(test, EXPECTED["cases"][f"grace{readers}-{strength}"]["litmus"], f"grace{readers}-{strength}")
        JUDGE.check_correspondence(EXPECTED)
        for name, litmus, reason in (
            ("grace1-weakretire", ["G2-grace-pin-fence-dropped"], "grace1-weakretire is declared positive and its litmus tests"),
            ("credit-nopark-two", ["L1-both-fences"], "credit-nopark-two is declared violation and its litmus tests"),
            ("grace1-seq", ["G99-absent"], "grace1-seq names an undeclared litmus test"),
            ("grace1-bumprelaxed", None, "grace1-bumprelaxed names no litmus list"),
            ("grace1-weakpin", ["G2-grace-pin-fence-dropped", "G4-grace-retire-fence-dropped"],
             "grace1-weakpin is declared violation and its litmus tests"),
        ):
            with self.subTest(name=name):
                drifted = json.loads(json.dumps(EXPECTED))
                if litmus is None:
                    del drifted["cases"][name]["litmus"]
                else:
                    drifted["cases"][name]["litmus"] = litmus
                with self.assertRaises(JUDGE.Refusal) as refused:
                    JUDGE.check_correspondence(drifted)
                self.assertIn(reason, str(refused.exception))

    def test_every_binding_entry_holds_and_each_of_its_mutants_drifts(self):
        self.assertEqual(JUDGE.transcription_drift(EXPECTED, read_repo), [])
        ids = [entry["id"] for entry in EXPECTED["bindings"]]
        self.assertEqual(len(ids), len(set(ids)))
        self.assertEqual(set(MUTANTS), set(ids))
        self.assertEqual([name for name, mutants in MUTANTS.items() if not mutants], [], "every binding entry has a mutant")
        self.assertLessEqual({"moved", "missing", "duplicated", "masked", "weakened"},
                             {kind for mutants in MUTANTS.values() for kind, _, _ in mutants})
        strong = sorted(entry["id"] for entry in EXPECTED["bindings"] if set(entry["orderings"]) - {"Relaxed"})
        self.assertEqual([name for name in strong if not any(kind == "weakened" for kind, _, _ in MUTANTS[name])], [],
                         "every binding stronger than Relaxed has an ordering-change mutant")
        entries = {entry["id"]: entry for entry in EXPECTED["bindings"]}
        for name, mutants in MUTANTS.items():
            for kind, path, replacements in mutants:
                with self.subTest(entry=name, kind=kind):
                    scoped = all(site["scope"] for site in (entries[name].get("production"), entries[name].get("kernel")) if site)
                    changed = mutated(path, replacements, keep=scoped)
                    drift = JUDGE.transcription_drift(EXPECTED, lambda other: changed if other == path else read_repo(other))
                    site = entries[name].get("production") if path.startswith("crates/") else entries[name]["kernel"]
                    symptom = f" {site['call']}{SYMPTOM[kind]}" if kind in ("lost", "missing", "duplicated") else SYMPTOM[kind]
                    self.assertTrue(any(line.startswith(f"{name}: ") and symptom in line for line in drift), drift)

    def test_the_cutoff_control_is_the_production_entry_with_the_cutoff_read_first(self):
        # The control's body is the production entrant's after the binding
        # mutant that moves the cutoff load ahead of the pin.
        normalized = JUDGE.normalized
        kernel = read_repo(CUTOFF)
        production = JUDGE.bodies(normalized(kernel), "fn entrant")
        control = JUDGE.bodies(normalized(kernel), "fn entrant_cutoff_first")
        self.assertEqual((len(production), len(control)), (1, 1))
        old, new = MUTANTS["entry-cutoff-load"][1][2][0]
        refusal_cfg = normalized('#[cfg(not(refusal = "keeps"))]')
        expected = production[0].replace(normalized(old), normalized(new)).replace(refusal_cfg, "")
        self.assertEqual(expected, control[0])

    def test_an_unbound_strength_a_wrong_kind_or_a_production_file_outside_the_transcribed_list_drifts(self):
        kernel = read_repo(KERNEL).replace("    const COMMIT: Ordering = Ordering::SeqCst;\n",
                                      "    const COMMIT: Ordering = Ordering::SeqCst;\n    const CUTOFF: Ordering = Ordering::SeqCst;\n", 1)
        self.assertEqual(JUDGE.transcription_drift(EXPECTED, lambda path: kernel if path == KERNEL else read_repo(path)),
                         [f"{KERNEL} transcribes CUTOFF in its strength and no binding entry binds it"])
        unnamed = copy.deepcopy(EXPECTED)
        unnamed["strengths"] = []
        self.assertIn("claim-load: the kernel names S::CLAIM_LOAD, which no declared strength of "
                      f"{KERNEL} defines", JUDGE.transcription_drift(unnamed, read_repo))
        misnamed = copy.deepcopy(EXPECTED)
        next(entry for entry in misnamed["bindings"] if entry["id"] == "claim-raise")["kind"] = "load"
        self.assertEqual(JUDGE.transcription_drift(misnamed, read_repo)[:2],
                         ["claim-raise: the production bound.fetch_max is no load",
                          "claim-raise: the kernel SLOT.claimed.fetch_max is no load"])
        def entry(declared, name):
            return next(item for item in declared["bindings"] if item["id"] == name)
        absent = copy.deepcopy(EXPECTED)
        entry(absent, "claim-load")["kernel"]["before"] = ["claim-raise", "S::fence_after_claim()"]
        unlocated = copy.deepcopy(EXPECTED)
        entry(unlocated, "claim-raise")["kernel"]["call"] = "SLOT.claimed.fetch_min"
        elsewhere = copy.deepcopy(EXPECTED)
        entry(elsewhere, "claim-load")["kernel"]["before"] = ["pass-bound-load"]
        for declared, line in (
            (absent, "claim-load: the kernel anchor 'S::fence_after_claim()' appears 0 times in its scope"),
            (unlocated, "claim-load: the kernel anchor entry claim-raise was not located"),
            (elsewhere, "claim-load: the kernel anchor entry pass-bound-load sits in another scope"),
        ):
            with self.subTest(line=line):
                self.assertIn(line, JUDGE.transcription_drift(declared, read_repo))
        commented = read_repo(KERNEL).replace("    S::fence_claim();\n",
                                              "    S::fence_claim();\n    // SLOT.claimed.load(S::CLAIM_LOAD);\n", 1)
        self.assertEqual(JUDGE.transcription_drift(EXPECTED, lambda path: commented if path == KERNEL else read_repo(path)), [])
        # Quote, comment and bracket delimiters inside char and string literals are literal contents: the lexer
        # consumes each literal whole, so the bound store and the scope and argument list that hold it stay intact.
        literals = read_repo(SEQUENCE).replace("        sequence.store(stable + 1, Ordering::SeqCst);\n",
                                               "        let _ = ('\"', '\\'', \"\\\" /* //\", b'\"', r\"*/\", '}', '{', '(', ')', ',');\n"
                                               "        sequence.store(stable + 1, Ordering::SeqCst);\n", 1)
        self.assertNotEqual(literals, read_repo(SEQUENCE))
        self.assertEqual(JUDGE.transcription_drift(EXPECTED, lambda path: literals if path == SEQUENCE else read_repo(path)), [])
        # After a char literal with a `\x` or `\u{...}` escape, or after a lifetime such as `'r`, the lexer reads the
        # following quoted string as one literal, so its `/*` is text and the bound store stays visible to the drift check.
        for prefix in ("let _ = ['\\x41','\"']; let _ = \"/*\";", "let _ = ['\\u{0_41}','\"']; let _ = \"/*\";",
                       "m!('r\"x\\\"/* /* */\");", "m!('br\"x\\\"/* /* */\");"):
            with self.subTest(prefix=prefix):
                shaped = read_repo(SEQUENCE).replace("        sequence.store(stable + 1, Ordering::SeqCst);\n",
                                                     f"        {prefix}\n        sequence.store(stable + 1, Ordering::SeqCst);\n"
                                                     "        // */\n", 1)
                self.assertNotEqual(shaped, read_repo(SEQUENCE))
                self.assertEqual(JUDGE.transcription_drift(EXPECTED, lambda path: shaped if path == SEQUENCE else read_repo(path)), [])
        narrowed = copy.deepcopy(EXPECTED)
        narrowed["transcribed"].remove(REGISTER)
        self.assertEqual(JUDGE.transcription_drift(narrowed, read_repo),
                         [f"{name}: {REGISTER} is not among the transcribed files"
                          for name in ("claim-load", "claim-raise", "entry-cutoff-load")])

    def test_drift_refuses_as_its_own_class_before_any_case_is_adjudicated(self):
        self.assertEqual(self.admit().returncode, 0)
        self.write_runs()
        path, replacements = MUTANTS["reserve-return-clear"][1][1:]
        changed = mutated(path, replacements)
        original = JUDGE.read_source
        with unittest.mock.patch.dict(os.environ, self.env):
            with unittest.mock.patch.object(JUDGE, "read_source", lambda other: changed if other == path else original(other)):
                report, receipt = JUDGE.derive(self.evidence, "0" * 40, "pr", toolchain=self.toolchain)
            healthy, _ = JUDGE.derive(self.evidence, "0" * 40, "pr", toolchain=self.toolchain)
        self.assertEqual((report["code"], report["verdict"], report["credited"], report["cases"]),
                         (2, "correspondence drift", False, {}), report)
        self.assertTrue(report["reason"].startswith("correspondence drift: reserve-return-clear: "), report["reason"])
        self.assertEqual((receipt["completion"], receipt["executed"]), ("correspondence drift", []))
        self.assertEqual((healthy["code"], healthy["verdict"]), (0, "credited"), healthy)

    def test_another_command_environment_or_case_set_is_refused(self):
        self.assertEqual(self.admit().returncode, 0)
        graph = f"--dump-error-graph={self.evidence / 'genmc-sb_sc.dot'}"
        manifest = self.manifest("sb_sc")
        for argv in (
            ["/usr/bin/genmc", *EXPECTED["options"], graph, manifest],
            [str(self.binary), "-rc11", graph, manifest],
            [str(self.binary), *EXPECTED["options"], "--bound=2", graph, manifest],
            [str(self.binary), *EXPECTED["options"], graph, self.manifest("sb_prior_rmw")],
            [str(self.binary), *EXPECTED["options"], graph, str(Path(self.temp.name) / "elsewhere/run-sb_sc/Cargo.toml")],
            [str(self.binary), *EXPECTED["options"], "--dump-error-graph=/tmp/stale.dot", manifest],
        ):
            with self.subTest(argv=argv):
                self.write_runs(argvs={"sb_sc": argv})
                report, _ = self.judge()
                self.assertEqual(report["code"], 2, report)
                self.assertIn("sb_sc ran", report["reason"])
        for env in (
            dict(self.lane_env("sb_prior_rmw"), CASE="sb_sc") | {"CASE": "sb_prior_rmw"},
            {"CASE": "sb_sc", "RUSTUP_TOOLCHAIN": "nightly-2026-07-27"},
            dict(self.lane_env("sb_sc"), RUSTC="/usr/bin/rustc"),
            dict(self.lane_env("sb_sc"), RUSTC_WRAPPER="sccache"),
            dict(self.lane_env("sb_sc"), RUSTC_WORKSPACE_WRAPPER="sccache"),
        ):
            with self.subTest(env=env):
                self.write_runs(envs={"sb_sc": env})
                report, _ = self.judge()
                self.assertIn("sb_sc ran with", report["reason"])
        for name, argv in (
                ("another dump name", [str(self.binary), *EXPECTED["options"], f"--dump-error-graph={self.evidence / 'other.dot'}", manifest]),
                ("a manifest of another repository path", [str(self.binary), *EXPECTED["options"], graph,
                                                           str(Path(self.temp.name) / "elsewhere/run-sb_sc/Cargo.toml")])):
            with self.subTest(host=False, argv=name):
                self.write_runs(argvs={"sb_sc": argv})
                with unittest.mock.patch.dict(os.environ, self.env):
                    report, _ = JUDGE.derive(self.evidence, "0" * 40, "pr", host=False)
                self.assertEqual(report["code"], 2, report)
                self.assertIn("sb_sc ran", report["reason"])
        relative = Path(manifest).relative_to(ROOT)
        for name, argv in (
                ("one case under another checkout", [str(self.binary), *EXPECTED["options"], graph, f"/srv/other/{relative}"]),
                ("one case dumping into another directory", [str(self.binary), *EXPECTED["options"],
                                                             "--dump-error-graph=/srv/other/genmc-sb_sc.dot", manifest])):
            with self.subTest(host=False, argv=name):
                self.write_runs(argvs={"sb_sc": argv})
                with unittest.mock.patch.dict(os.environ, self.env):
                    report, _ = JUDGE.derive(self.evidence, "0" * 40, "pr", host=False)
                self.assertEqual(report["code"], 2, report)
                self.assertIn("another evidence directory or checkout", report["reason"])
        for falsy in (None, 0, ""):
            with self.subTest(host=falsy):
                self.write_runs(argvs={"sb_sc": [str(self.binary), *EXPECTED["options"], graph, f"/srv/other/{relative}"]})
                with unittest.mock.patch.dict(os.environ, self.env):
                    report, _ = JUDGE.derive(self.evidence, "0" * 40, "pr", host=falsy, toolchain=self.toolchain)
                self.assertIn("sb_sc ran", report["reason"])
        self.write_runs()
        identity = JUDGE.read_json(self.evidence / "identity.json")
        (self.evidence / "identity.json").write_text(json.dumps({**identity, "binary": {"path": ""}}))
        with unittest.mock.patch.dict(os.environ, self.env):
            report, _ = JUDGE.derive(self.evidence, "0" * 40, "pr", host=False)
        self.assertIn("the toolchain record names no path for binary", report["reason"])
        (self.evidence / "identity.json").write_text(json.dumps(identity))
        (self.evidence / "genmc-extra.txt").write_text(positive())
        report, _ = self.judge()
        self.assertIn("outside the pr profile ['extra']", report["reason"])

    def test_pins_that_contradict_the_identity_are_refused_on_and_off_the_host(self):
        """pins.txt is the receipt's provenance, so a credited judgment requires it to be the lines identity.json's
        record gives, on the lane's host and away from it."""
        self.assertEqual(self.admit().returncode, 0)
        self.write_runs()
        pins = (self.evidence / "pins.txt").read_text()
        (self.evidence / "pins.txt").write_text(pins.replace("genmc sha256 ", "genmc sha256 0", 1))
        for host in (True, False):
            with self.subTest(host=host), unittest.mock.patch.dict(os.environ, self.env):
                report, _ = JUDGE.derive(self.evidence, "0" * 40, "pr", host=host, toolchain=self.toolchain)
                self.assertEqual(report["code"], 2, report)
                self.assertIn("pins.txt is not the provenance identity.json records", report["reason"])



class CheckLine(unittest.TestCase):
    """`check_line` over the recorded inputs that the tools crate's `genmc::case` tests read too."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-genmc-line-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        recorded = ROOT / "scripts/judge-genmc-fixtures/check-lines.json"
        try:
            self.recorded = json.loads(recorded.read_text())
        except (OSError, ValueError) as error:
            self.fail(f"the recorded inputs {recorded} cannot be read: {error}")
        package = self.root / "package"
        (package / "src").mkdir(parents=True)
        (package / "src/k.rs").write_bytes(self.recorded["kernel"].encode())
        (self.root / "expected.json").write_text(json.dumps({"package": "package"}))

    def line(self, message, file="src/k.rs", kernel=None):
        if kernel is not None:
            (self.root / "package/src/k.rs").write_bytes(kernel.encode())
        with unittest.mock.patch.object(JUDGE, "ROOT", self.root), \
                unittest.mock.patch.object(JUDGE, "EXPECTED", self.root / "expected.json"):
            return JUDGE.check_line({"file": file}, message)

    def test_a_check_line_is_its_one_live_invocation_counted_by_line_feeds(self):
        sizes = [len(self.recorded[key]) for key in ("lines", "counts", "shared", "first_lines", "renamed")]
        self.assertEqual(sizes, [20, 21, 6, 7, 7])
        for message, line in self.recorded["lines"].items():
            with self.subTest(message=message):
                self.assertEqual(self.line(message), line)
        for message, count in [*self.recorded["counts"].items(), ("\ud800", 0), (7, 0)]:
            with self.subTest(message=message):
                with self.assertRaises(JUDGE.Refusal) as refused:
                    self.line(message)
                self.assertEqual(
                    (refused.exception.code, str(refused.exception)),
                    (JUDGE.TOOL_FAILURE, f"the check {message!r} is the message of {count} check! invocations in src/k.rs"),
                )
        for message, shared in self.recorded["shared"].items():
            with self.subTest(message=message):
                with self.assertRaises(JUDGE.Refusal) as refused:
                    self.line(message)
                self.assertEqual(
                    (refused.exception.code, str(refused.exception)),
                    (JUDGE.TOOL_FAILURE,
                     f"the check {message!r} stands on line {shared} of src/k.rs with another check! invocation"),
                )
        for row in self.recorded["first_lines"]:
            with self.subTest(kernel=row["kernel"]):
                if row["line"] is not None:
                    self.assertEqual(self.line(row["message"], kernel=row["kernel"]), row["line"])
                    continue
                with self.assertRaises(JUDGE.Refusal) as refused:
                    self.line(row["message"], kernel=row["kernel"])
                self.assertEqual(
                    (refused.exception.code, str(refused.exception)),
                    (JUDGE.TOOL_FAILURE,
                     "src/k.rs starts with #! and not with #![, a line the scan of check! invocations does not read"),
                )
        for row in self.recorded["renamed"]:
            with self.subTest(kernel=row["kernel"], message=row["message"]):
                if row["line"] is not None:
                    self.assertEqual(self.line(row["message"], kernel=row["kernel"]), row["line"])
                    continue
                with self.assertRaises(JUDGE.Refusal) as refused:
                    self.line(row["message"], kernel=row["kernel"])
                self.assertEqual(
                    (refused.exception.code, str(refused.exception)),
                    (JUDGE.TOOL_FAILURE,
                     f"src/k.rs gives check another name with as on line {row['renamed']}, "
                     "a name whose calls the scan of check! invocations does not read"),
                )

    def test_every_declared_check_is_one_live_invocation_of_its_kernel(self):
        visited = 0
        for name, declared in EXPECTED["cases"].items():
            for index, message in enumerate(declared.get("checks", [])):
                visited += 1
                with self.subTest(case=name, message=message):
                    self.assertEqual(JUDGE.check_line(declared, message), falsifier_line(name, index))
        self.assertGreater(visited, 0)


if __name__ == "__main__":
    unittest.main()
