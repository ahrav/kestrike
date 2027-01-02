# 2027-01-02. Credit the 8 rows of the ledger checkpoint-recovery at `cc1c7165c6f6`

The 8 rows of `verification/checkpoint-recovery/ledger.json` read `credited`.
The credit names the commit `cc1c7165c6f6944fc6cf99cf99b54af53f6f2e6f` and
speaks for that commit alone.

Each row has three receipts in `verification/checkpoint-recovery/receipts/`:
`<row id>.run1.json` and `<row id>.run2.json`, two live judgments over two runs
of its lane, and `<row id>.mutant.json`, the judgment that refused its mutant by
the row's own text. All 24 receipts name that commit. Each one's commit and the
digest of the row judge that it names were compared with that commit ahead of
the validator, which passes a receipt that names another.

**The former credit stays true for its own commit.** The rows were credited
before at `a131ec793089df6a134441aae75a8d140e292ae5`, by [the decision of that
credit](2026-12-31-2105-ledgers-credited.md), which spoke for that commit alone.
Its 24 receipts of this ledger leave the directory with this change, and the
history holds them: they stand at `81e6fe50f24be333b0f8b390ad3666d549676540`,
the parent of this change.

This replaces, for this ledger alone, the first paragraph of [the decision that
opened the rows](2026-12-31-2240-ledgers-open-again.md), and its sentence that
names the landing of 4 January 2027. The rows of every other ledger keep their
status.

No file under the 25 entries of `frozen_paths` in
`verification/checkpoint-recovery/project.yaml` differs between the judged
commit and the parent of this change.

**A reading ahead of the credit, by hand, which is no receipt.** Each of the
eight mutants was planted alone in a clean tree of the judged commit's product
files, and the tests of its row ran: each was refused by its row's own text.
Without a mutant every test and control of the eight rows passed.

**In five rows one test carries that refusal.** The others fall by another text
or pass under the mutant:

- `d-ended-fill-keeps-its-accepted-writes`: of the nine tests of its record
  `net::put_tests::a_cancel_during_writes_keeps_the_fill_until_its_writes_end`
  alone falls by the row's text. Two fall by another text, and six pass.
- `d-write-right-holds-its-extent`: of two,
  `storage::writable_tests::an_abandoned_fill_with_a_write_in_flight_is_held_until_its_last_terminal`.
  The other falls by another text.
- `d-closed-release-recovers-intact`: of two,
  `storage::volume::warm::suffix_sim_tests::a_slot_kept_under_open_admission_gives_a_refill_other_units_and_its_entry_loads_intact`.
  The other falls by another text.
- `d-late-terminal-leaves-recovery-unchanged`: of two,
  `storage::volume::authority_tests::a_write_terminal_after_a_withdrawal_counts_nothing_written_and_publishes_nothing`.
  The other passes.
- `d-buffer-held-until-its-terminal`: of three,
  `storage::device::table_tests::cancel_quarantines_and_only_the_terminal_event_frees`.
  The other two pass.

**Sentences that moved since 2 December.** The agreed sentence of no row of this
ledger changed. The records of three rows changed their `invariant` since they
were first laid, by a program over names and hours; what each change says stands
in its file under `verification/intake/`:

- `d-closed-release-recovers-intact`: its record, laid on 15 December, moved on
  17 December and on 1 January, the second time behind the former credit. It is
  **narrower for a deployment.** Since 17 December it says that the entry's last
  block can land between the crash and the fence, that the intact read is
  claimed for the case in which it does not, and that the claim assumes a fourth
  premise, NEW-EXCLUSION. Since 1 January it states the clock, the samples and
  the cases of its fixture, and it states END-foreign as an external assumption.
  Which way that second change went is not said there.
- `d-held-write-extent-refuses-reservation`: its record, laid on 15 December,
  moved on 18, 24, 29 and 30 December. **It reads more, and one outcome is
  another one.** Readings and one run were added. Since 29 December the extent
  of a failed write is kept and the next fill is refused, where the older words
  had the extent filled again.
- `d-cancelled-command-keeps-custody`: its record, laid on 17 December, moved on
  20 December and is **stricter:** it names two more samples, one ahead of the
  cancel and one directly behind it.

No other record that a row of this ledger names changed its `invariant` since 2
December.

For the row `d-buffer-held-until-its-terminal`: the member `reference` of its
record moved since the former credit, and nobody held its new text against the
row; the record's invariant did not move. By a program over counts, four of its
sentences stand as they stood, one was written anew and two are new.

`verification 0.2.0`, sha256
`80cbb8759f0c4e2cebf2021e9a193bfa69430ea2719d78ebc3e63f1e7aea6093`, read the
ledger with these receipts and the judged commit as its freeze at exit 0, and
`formal 0.1.0`, sha256
`b19b286f6e32af94e3b05195b25d0a0662371273954be10f546526b2be2af6d4`, read the
contract under `formal/` at exit 0. Neither stands in this tree.
`formal/project.yaml` keeps the commit that it names: no check asks that it be
the one of this credit.

A credit covers the part of a row's sentence that its `bounds` name, and no
more.
