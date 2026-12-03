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

## Landing

- **2026-11-28. A pull request lands behind a local gate on the merged tree and the read of both automated reviewers on its head, with no review thread left open, as one merge commit.** Reason: `main` then holds only trees a gate ran on, and each change keeps its history. A blocker a reviewer raised is fixed, or its decline is confirmed by a second reading, before its thread closes.

## Recovery

- **2026-12-03. Every check that can end a warm load unloadable records the cause of its refusal at the check, `Saved`, `Limit` or `Clock`, and the open's reason prints it behind the refusal's code; a load that ends unloadable with no recorded cause holds.** Reason: a later step that acts on the cause reads the class of the rule that refused, so a reading taken after the check cannot assign a class the check did not see. A check of the reader's own limits that fails records no cause, whichever code its end reads, so that load holds.
- **2026-12-03. A warm load refused with the recorded cause `Saved` or `Limit` reopens its shard cold on every device kind, `ebs` among them.** Under five conditions, each held by itself (nothing of the device unread, an authority and an identity that stand, completed coverage fencing, and a cold root decision over the same pair that would reset or format), the owner's composition drops the named checkpoint with its cut and ancestry by one exact-version write of the shard record, keeping coverage and generation, and the next incarnation opens cold; every other refused load holds, a load with no recorded cause among them. Reason: no retry changes such a refusal, so a hold keeps the shard unavailable until an operator acts. A device whose load is refused for a limit or a build difference reopens cold where it held before, so a build that brings such an incompatibility rolls out in steps sized by the origin's load and the refill, and every store client that can hold the checkpoint runs a build that admits the cleared record before any composition drops.
