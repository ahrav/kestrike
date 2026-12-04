# Decisions

Decisions that change what this repository holds, each with its reason. A new decision is added at the end with its date. A decision that replaces an earlier one names it.

## Tooling

- **2026-11-27. The repository's tooling is written in Rust, in one crate, `crates/kestrike-tools`, with one binary; a caller starts a tool as `bash scripts/tool.sh <tool> <arguments>`.** Reason: one language for the product and its tools, one build, and one place for the rules the tools share. A tool's contract is its arguments, its exit codes and the bytes it writes.
- **2026-12-02. Every Python file of the repository is ported to Rust, unless the tooling it needs does not exist in Rust.** Reason: the owner's word. A file that stays Python is named with that one ground. The Python files under a path that `frozen_paths` of `chaos/project.yaml` lists stay as they are while the chaos contract freezes those paths; their port is decided with that contract.
- **2026-11-27. A port keeps what its script checks, the script's defects included; a change to what a tool checks is a decision of its own.** Reason: a port is held to its script by runs of both on the same inputs, and a repaired defect would hide in that comparison. Each pull request states its differences from the script or says that there are none.
- **2026-12-01. Every commit on the first-parent line of `main` holds one implementation of each tool.** The change that makes a Rust tool startable deletes its script and the script's self-test. Reason: two implementations of one tool drift. Library code of a tool may land ahead of that change; while a rule stands in a Rust module and in a Python file that stays, the pair has a row in "Rules held twice" of `docs/agents/tools.md`, and the row leaves with the script.
- **2026-11-27. No comment in the Rust sources names the Python a port was written from.** Reason: such a comment is false from the day the script is deleted. The pull request and the guide's table name the original.
- **2026-11-27. The launcher asks Cargo on every call and takes no lock between the build and the start of the tool.** Reason: a call must run the tool of the checkout as it stands, and a lock held across the start would serialize every caller.
- **2026-11-27. The tools crate takes no new dependency and no second pattern engine without a decision recorded here; a new dependency is pinned to an exact version.** Reason: every dependency is built in each lane and reviewed once. A row of the manifest that names a minimum version is pinned when it next changes; until then that row and the transitive dependencies resolve when a checkout first builds, since the workspace tracks no lock file.
- **2026-12-02. The tools crate keeps compiling for a target that is not Linux.** Reason: a developer's machine builds the launcher's binary too; one check off the landing path holds it.

## Judges and receipts

- **2026-11-28. A tool acts with the authority of the process that starts it, and a record that a gate credits is computed over the bytes it names, in one read.** Reason: a path that is tested by name and then read again can change between the two.
- **2026-12-01. A receipt names a compiled judge by a digest that the build computes over that judge's source files, and names a script that still judges by the digest of its file.** Reason: a key of a receipt names what judged.

## Tests

- **2026-12-03. The readiness self-test's cases that assert words of committed runbooks, guides and records are Rust cases over committed tables under `crates/kestrike-tools/tests/readiness_words/tables/`.** A change that changes a document's words changes the row in the same pull request, and, while `scripts/test-readiness.py` stands, the script's line for the same case. Another self-test that asserts a document's words keeps them until its own port. Reason: the expected words then stand where a change of a document can edit them without writing Rust.
- **2026-12-03. The product crate takes no dependency on the tools crate; a test of the product crate that needs a function of the tools crate starts a tool through the launcher.** Reason: a development dependency is compiled into every test target of the product crate, the simulation worker's among them.

## What is committed

- **2026-12-03. No microbenchmark is committed, and no profiling output, research note, experiment log or other research artifact. A benchmark is committed only as an end-to-end measure, with the harness and the baseline it needs, that a decision recorded in this file names with the reason the project cannot do without it; an end-to-end measure the tree holds on this date stays, and the work that holds it records that decision here. A record that a test, a lane or a checker reads, a record that a guide under `docs/agents/` or a contract under `chaos/` requires the tree to hold, such as the chaos loop's records under `chaos/loop/`, and a tool's fixtures, are not research artifacts.** Reason: such files add bloat and pollute the repository, and every reader and every later change has to carry them.

## Landing

- **2026-11-28. A pull request lands behind a local gate on the merged tree and the read of both automated reviewers on its head, with no review thread left open, as one merge commit.** Reason: `main` then holds only trees a gate ran on, and each change keeps its history. A blocker a reviewer raised is fixed, or its decline is confirmed by a second reading, before its thread closes.
- **2026-12-03. A blocker a reviewer raised is fixed, or its decline is confirmed by a second reading that reviewers who did not raise the finding make, before its thread closes, and the section "Findings" of `REVIEW.md` governs how a finding's thread closes.** Reason: the decision of 2026-11-28 above named no reader of that reading and did not say how it stands beside `REVIEW.md`. This decision replaces the last sentence of that one.

## Guidance

- **2026-12-03. Where a change has rewritten a sentence of `AGENTS.md` or of a guide under `docs/agents/` that sent a decision of the work to a person, the sentence states the condition under which the act is taken and where the decision is recorded; a sentence not yet rewritten binds as written until a change of its own rewrites it; a gate on a credential, an account, stored evidence or a frozen path keeps its approver.** Reason: the section "Ownership and autonomy" of `AGENTS.md` gives each decision of the work to the one who does it, and a reader who met "ask the user" beside "Don't ask" could not follow both. A sentence not yet rewritten binds because the section lifts no narrower rule. A gate stays because the act it holds is blocked on purpose.

## Measurement cell

- **2026-12-03. The exercise's owner serves its commands over one Unix stream socket, `owner.sock` in the state directory, as one JSON line per request and per reply, with one connection, one operation in flight, a 1,024-byte request buffer, and non-blocking calls alone.** A reply names the owner's session and the request's id, and a client asks the session ahead of its first operation. Reason: the thread that serves the socket also steps the volume, so a call that waited on a client would hold the device's work.
- **2026-12-03. `fill` writes a cycle's pattern once: it appends one synced ledger row behind each acknowledgment, ahead of its next request, and it ends with an error where the ledger already holds an act.** Reason: the ledger is the history `check` judges, so a row stands only for a write the owner acknowledged, and a second `fill` would acknowledge versions the ledger already holds. A `fill` that was cut leaves its acts on record to `check`.
- **2026-12-03. `check` judges a read's bytes against the pattern itself: the owner's reply to a completed read carries the version and the bytes under the outcome `hit` or `error`, and `check` applies rule 1 to those bytes under either word.** Reason: the owner is the code under exercise, so the verdict on a read's bytes is made by `check`.
- **2026-12-03. Rule 6's takeover boundary comes from a runner that orders both cells' histories; `check` passes an absent boundary, so every history that reaches rule 6 fails it and reads `check:6`.** Reason: the boundary is the instant at which the former owner's right to acknowledge ends, and the runner that reads both cells is the one observer of that instant.
- **2026-12-03. The cell's operations keep a read's bytes only while `keep_hits` is set; the exercise's serving loop sets it, and the measure command's path leaves it false.** Reason: a measured span holds the device's work alone, and the copy of a hit's bytes would stand inside it.

## Single-reach shards

- **2026-12-03. A single-reach bring-up whose authority stands over a volume of another build's format ends the process with a fault and raises no retirement request, and the zone loop reads `foreign-format` as a retirement request only on a shard of shared reach.** Reason: a retirement request is served by the flip of exit B in `RB-retirement`, and the flip refuses a shard whose record states single reach (`flip_for` returns `SingleReach` with no write), so such a request could never be served; the shard takes the stop that `RB-blocker` gives a single-reach shard.
