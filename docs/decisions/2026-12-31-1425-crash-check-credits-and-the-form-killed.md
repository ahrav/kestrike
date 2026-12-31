# 2026-12-31. Hold the crash check's credits to the ledger, and let the first `reuse` state the form `killed`

This file replaces in part two entries of [Decisions](../DECISIONS.md): the
entry of 2026-12-15 that opens "Four ignored cases of `gated::crash` run one
cycle of a crash with device writes outstanding on the gated owner", and the
entry of 2026-12-16 that opens "Two ignored cases of `gated::late_completion`,
`settle` and `quiet`, run with the gated `start`'s instant `late`". Where this
file and one of them differ, this file holds. Paths are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`. The file says what
was decided and why. The code of `gated/crash.rs` and `gated/late_completion/`
holds each rule with its order and its exceptions, and `gated/guide.md` states
the commands.

**What the crash check takes from a reuse record.** The record is the word of
the command that is under judgment. The check takes it as far as the recovery
ledger bears it out:

- A count of covered ranges needs a ledger row of a refill behind it. Reason:
  `reuse` appends a refill's row ahead of its question for the coverage. So a
  coverage with no row cannot be told from one that no pass obtained.
- Where the ledger's rows show that a later start filled a key first, an
  earlier record that lists the key gives no evidence for a failure. Reason: no
  pass behind the earlier start could have read that key.
- A miss that an earlier recovery's record carries counts only where the
  confirmed ready record of that recovery names the judged cycle's workload.
  Reason: the check reads a miss by that workload, so a miss under another one
  says nothing of the cycle.
- A session one ledger row short of its acknowledged acts could be admitted. It
  no longer is where the act that lacks its row is an invalidation. Reason: an
  acknowledged invalidation binds a later recovery. With no row the check has
  no version to hold a hit to, and a recovery that served the covered version
  could pass. The rule goes by the count of acknowledged acts that the session's
  own record states. An acknowledgment behind that count leaves the check no
  trace.

The check rests on one `reuse` and one `check` behind one start, as the guide
orders them. It does not detect every cycle in which one of them ran twice.

**The form `killed`.** In the guide's order of commands the first tenure's
`reuse` states this form, and no `settle` runs. The command `settle` can write
the same word, so the word alone does not say which command wrote it. `reuse`
returns behind its last reply, and in the form's first cycle on a device a
later command's ask then found no write outstanding. So the pass itself asks
the owner at its refills, and it states the form only where a later call of the
same pass ended with an error of the channel. That error does not show that the
kill was its cause. No rule of `check` shows that the host rebooted or that the
kill came behind the line `INSTANT late`. The owner's record counts payload
writes and metadata commands, and a metadata command can be a read. So a cycle
of this form does not by itself show that a write was outstanding at the ask,
and no record shows one at the signal.

**The late judge.** A key whose refill the last `reuse` saw acknowledged, and
whose refill has its ledger row, fails a late cycle where the check judges a
miss of the key's first read, also where no interrupted session owed that fill.
Before, a miss that nobody owed was excused. Reason: the owner acknowledged the
refill in the judged tenure, and a read in the same tenure did not find the
key. The rule rests on the size of the tenure: a smaller one could evict the
key for space. A count of refills that the ledger does not bear out lets no
late cycle pass, for the reason that the first rule above gives. Behind a
refused open of a late cycle the hits that the scan had read are judged by
their bytes. Before, they were dropped. Reason: a refused open says nothing of
the bytes that an owner served.

**The calls for a planned handoff.** The gated owner calls `gated/handoff/`
where its duties are built, in its serving turns and in one branch of its
close. Each answer is the one for an owner without a handoff, and no command
arms one. Reason: `gated/owner.rs` is one of the files that judge a device run,
and this project counts a recorded run only while those files keep their bytes.
With the calls in place, the change that brings the handoff need not touch that
file. If that change does not land, the calls and `gated/handoff/` are removed.

What a reader sees: a cycle no longer passes where its result would rest on a
coverage or a count of refills with no row, or where a session's own record
counts an acknowledged invalidation that has no row. The ledger's rows name no
extent, so the rule on the coverage does not show that a refill covered a
recorded range.
