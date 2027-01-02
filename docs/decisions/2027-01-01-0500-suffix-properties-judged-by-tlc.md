# 2027-01-01. The formal binary judges one property of each suffix model by TLC

`formal/ledger.json` holds two targets by the backend `tlc`, each over the TLA+
text that Quint 0.33.0 makes of a module. The `formal` binary that
`judge_builds` pins gave each property the status `held-bounded`:

- `ClosedReleaseUnclaimed`, on `tla/suffixClosed` within 12 steps from the
  initial state: 42,207,833 distinct states, none left on the queue, and the
  witness `neverClosedReleaseRecovered` reached.
- `suffixCase_attempt_StaleAttemptServesNoHit`, on `tla/suffixAttempt` within 18
  steps from the initial state: 8,605,150 distinct states, none left on the
  queue, and the witness `suffixCase_attempt_neverRecoveredOldBytesRefused`
  reached.

TLC is the jar of the version 2026.12.27.014309. The binary was built against
another one, so the field `tool_version_verified` reads false in both records.
TLC tells states apart by a fingerprint. It gives the chance that two states
shared one, so that it missed a state, as 2.2E-4 at the first search and 1.1E-5
at the second by its formula, and lower by the fingerprints that it found.

Both checks ran on one aarch64 Linux host, by the Java runtime that TLC prints as
"Eclipse Adoptium 21.0.12.1 64bit". The host, its system and that runtime are
trusted and unproved, as the parts under `trusted_base` are. The records hold
none of the three, and no sum of the runtime was recorded with the checks. The
JDK that `verification/tlc/expected.json` declares is the repository's lane's: the
same version, built for x64.

Each status is a bounded check of a model. No trace ties either model to the
code, so neither is a conformance check, and none of them says what an owner on
a device does. [The clause on the traces is of the checked pin. Since the change
that added the record `suffix-closed-trace-correspondence` two traces of eight
steps each tie `suffixClosed` to the code. They do so on their own two runs alone
and support neither verdict, and neither is a conformance check still. No trace
ties `attempt`.] So the clause "that no trace ties to the
code" of the entry of 2027-01-01 in `docs/DECISIONS.md` no longer holds for
`suffixClosed`, and that file keeps its words. The other properties of the two
modules stay with the Quint lane alone.

`formal validate` does not read what a property says: it ends green where the
body of `ClosedReleaseUnclaimed` is emptied under its name. What shows that the
statement which was checked is the one in the tree is a comparison of bytes. At
this change each file under the `paths` of both targets has the sum that it has
at the pinned commit. No check of the repository repeats that comparison. So a
later change of one of these files sets each property that reads it back to
`unchecked` in the same change, until the binary has checked it again; a change
of `quint/suffix.qnt` does so to both. A change of a property's agreed text or of
the name that is checked, and one of its target, the target's selector or its
bounds, does the same.

These three edits, as ruled on 1 January 2027, leave both verdicts as they stand:
the item on the runtime, the system and the host under `trusted_base` of
`formal/project.yaml`, the clauses of `d-premise-end` in
`formal/ledger.json` on an orderly end and on a range of a shared drive, and the
clause of `d-standing-suffix-closed-admission-model` there on the two traces, with
the records that its last sentence names. The
pinned build takes none of the three places into a check's command, into a comparison with
the pin or into a status. No source of it reads `trusted_base`. Of `uncovered`
it asks that each entry have an `item` and a `why` that are not empty, and it
looks for the id of a hypothesis in an `item`; the ledger holds no hypothesis.
Every other byte of both files is what the change that laid both verdicts
landed, both records, the files under the `paths` of both targets and the sum of
the TLC jar stand as they were at the checks, and `formal validate` of the pinned
build ends at 0. Other words in any of the three, another runtime and another build
each need a ruling of their own.

Reason: both properties were agreed, and no judge of the contract had decided
them. The binary's search goes over the same model and bound as the lane's.

**The pin.** `commit` is `5609402b7b1f6c68b35af680116290840ae4dc2a`, a commit of
`main` that holds both texts.

- The commit that `formal/project.yaml` pins and the freeze commit of a
  verification ledger may differ, since each names the commit at which its own
  checks were made.
- Only the work that keeps the formal contract changes `formal/project.yaml`.
  Work that needs another commit or another build asks for it in one line, with
  the commit's full id, the build's whole sha256 and the reason, and waits for
  an answer by name, since silence is no leave.
- The pinned build was taken together with its source, the plugin's commit
  `145bd4b0b2b7`, from which two hosts made these bytes. Two builds of that one
  tree under two home directories gave two sums. A build with another sum is
  not the pinned build, whatever its source.

**What the contract still owes.** No property of it lacks a verdict. The two
edits that waited are made: `trusted_base` of
`formal/project.yaml` names the Java runtime, the system and the host of both
checks. The entry `d-premise-end` of `formal/ledger.json` tells the restart of an
owner that stopped in order on the same host from the next tenure on one range of
a shared local drive. No sum of the runtime was recorded with the checks, so their
records cannot show that another run used the same one.

**What this replaces.** Each entry keeps its words, and earlier amendments of
them remain in force. The entry of 2027-01-01 in `docs/DECISIONS.md` names the
same statements of that page.

- The entry of 2026-12-28 there on the two suffix models: that the binary gives no
  verdict on either. Its four causes are the reasons for which the checks of that
  day gave none. The targets start TLC now, on a text that stands in the tree, in
  the place of Quint and the checker that it starts by itself; `check_timeout_s` is
  16200 and no longer 900; and the pinned commit holds both modules. Its last
  sentence, that every attempt of an earlier tenure has ended, is overtaken by
  `d-premise-end`, which speaks of the open writes of the tenure ahead.
- The entry of 2026-12-31 there on the two properties that return as work that
  is owed: that no verdict stands on either, and that the formal contract stays
  open with that.
- The entry of 2026-12-31 there on the pin: the commit `a131ec793089` and its
  reason.
- `2026-12-31-2105-ledgers-credited.md`: that the formal contract pins the
  freeze commit, that no verdict of any build stands for either property, and
  the sentence "What else parts the two builds was not established", of which
  the third point above says what is known now.
