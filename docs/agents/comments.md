# Comments

Read this before changing source comments, as `AGENTS.md` directs.
`scripts/forbid-comment-markers.sh` rejects comment-lint override markers and
the tool `tracker-references` rejects tracker references; the other rules
below need judgment.

## A comment describes the code and nothing else

A comment states the behavior, invariants, edge cases, and non-obvious reasons
of the code it annotates. A reader with no access to the PR, the issue tracker,
or chat history understands it from the code alone.

Never write these:

| Category | Example |
| --- | --- |
| Tracking IDs | `// F-011: BatchValidation error variant` |
| PR or review references | `// the add-counting-filter-tally change`, `// per review feedback` |
| Provenance | a file, class, method, or parameter name from the implementation this code was ported from |
| Parity justification | `// matches the original`, `// same as the reference codec` |
| Test justification | `// Added to cover finding F7` |
| History | `// Previously used a linear scan`, `// Moved from old_engine.rs` |
| Status | `// for now`, `// not yet wired`, `// will become` |
| Conversation | `// Good catch`, `// Note to reviewer` |

One reference is allowed: the academic source that defines the invariant, for
example `(Lamport, *Paxos Made Simple*, 2001, P2c)`. When behavior diverges
from a reference implementation, state the Rust behavior and the language
reason for it. The reason for a change belongs in the commit message or issue
body under [the issue workflow](issue-tracker.md).

```rust
// BAD: Previously compared by round only, changed to include NodeId
// GOOD: Proposals are ordered by (round, NodeId); equal rounds break on proposer identity.

// BAD: Added per reviewer suggestion to reject stale prepares
// GOOD: A prepare below the promised number is rejected; accepting it would break the promise.

// BAD (test): decodes the same way as the reference codec
// GOOD (test): 'W' decodes to nibble 0, so an all-'W' tail yields eight zero bytes.
```

## Tracker references

No tracked file names a tracker item or a code review: code, comments,
documents, records and test fixtures alike. A reference is a number behind `#`,
a number behind the words issue, ticket, pull request or PR, a link to an
issue or a pull request, or a record member that holds such a number. A
reference tells a reader nothing without the tracker, and it goes stale when
the item closes or the tracker moves.

State the fact the reference stood for. Where a record names the work that
owns a gap or delivers an input, name that work by what it delivers, in
lowercase words joined by hyphens, as `store-qualification` or
`failover-completion`. A tool compares such a name as text and reads no
tracker.

`bash scripts/tool.sh tracker-references --commit HEAD` reads every file of
the head's tree, and `--staged` reads each file that the index changes against
`HEAD`, whole and from the index. The tool exits 1 and lists each reference by
file and line, and exits 2 where Git fails. The pre-commit hook runs the
staged form and the `tracker-references` workflow the other. A file that
already holds a reference therefore fails the hook on its next change, until
the reference is gone.

The tool's help, `-h`, lists the forms it reports and the uses of `#` before a
number that it passes. The rule stands in
`crates/kestrike-tools/src/tools/tracker_references/rule.rs` with its cases.
It reads text and cannot tell every count from every citation, so it holds to
these readings:

- A number behind a tracker word is a reference, also behind the word's
  plural and also where the number starts the next line. Reword a count that
  follows such a word.
- A member named `issue` or `pull_request` whose value starts with a number
  is a reference. Name the member otherwise where it holds text.
- An AArch64 immediate passes in the instruction forms the rule names: a
  memory operand, a shift or an extend, a trap mnemonic or `msr` where an
  instruction may start, and the operand list of a mnemonic of its list. The
  list covers the instructions the tree uses; add a mnemonic to it with a
  case when an instruction needs one.
- The number of a protocol Report passes with one or two digits, and
  `Report` and its number may stand on two adjacent lines. A barrier's option
  and a checker's count pass with one or two digits as well.
- A frame of a Rust backtrace, a sanitizer's or a debugger's frame and a line
  of the fuzzer's log pass by their form. A quoted frame of one symbol passes;
  the same words outside quotes are reported.

The check passes two sets of files, which stand as they are until the chaos
contract changes with its owner:

- the paths the chaos contract freezes (`frozen_paths` of
  `chaos/project.yaml`, read from the tree the check scans), and the paths
  the rule holds by name: the readiness claim `chaos/READINESS.md`, the
  ledger `chaos/ledger.json`, the receipts, the run evidence and the judges'
  cases (`chaos/receipts/`, `chaos/runs/`, `chaos/tests/`), and the chaos
  tools' recorded cases (`crates/kestrike-tools/tests/chaos_recorded/` and
  `crates/kestrike-tools/tests/chaos_contract_streams/`). A run receipt binds
  by digest the row it judges and its scenario row, each without its
  top-level status, its run's evidence files and the build of the judges and
  the harness; [the chaos guide](chaos.md#when-the-receipts-of-record-are-made-again)
  states when a receipt is made again. Run with `--check-claim` on a contract that has no other finding,
  the contract check holds the claim to its render of the ledger, the project
  file and the receipts. The three directories of cases are passed whole:
  their recorded rows and fixtures stand as recorded, and the Rust cases and
  the fixture guide beside them are left unread with them. The campaign's
  interview, survey and loop records are read like any other file.
- the `issue` member of the campaign supervisor's known-findings rows
  (`crates/campaign-supervisor/src/campaign/known.rs` and `seeds.rs` with their
  cases, and the example in `crates/campaign-supervisor/README.md`). The sweep
  status prints it and a frozen chaos judge reads it. Every other reference in
  those files is reported.

A quotation names the work as well. Where a quoted text, script or command
gives a tracker number, the name of the work stands in its place in square
brackets, and the words around the bracket stay as quoted. The sentence that
introduces the quotation, or one beside it, says what the bracket holds.

## What to document

Document a non-obvious reason: an invariant, a contract, an ordering or safety
requirement, a tradeoff, or a failure mode the signature does not convey.

- A module file (`//!`) states its purpose and the invariants it owns.
- A public or `pub(crate)` type, enum, or trait (`///`) states its role, the
  invariants instances uphold, and what a variant or field means when its name
  does not say.
- A public or `pub(crate)` function (`///`) states preconditions, side effects,
  errors, and the reason it exists when its name and signature leave that
  unclear.

The test is the reason, not the visibility. A trivial accessor needs no doc
comment; a function whose correctness depends on an unstated precondition does.
Delete a comment that restates the code.
A test comment states the property the test asserts and why.

## Self-check

1. Does the comment cite a finding ID, PR number, or reviewer? Delete it.
2. Does it name a symbol from a ported source, or justify behavior by parity
   with one? Delete it.
3. Does it say when or why the code changed instead of what it does? Rewrite it.
4. Does it restate the code, or describe where the code is headed? Delete it.
5. Would it make sense to someone who has never seen the PR? If not, rewrite it.
