# A waiting start of a planned handoff fails where its clean-up failed

**2027-01-02. The start of the host that has to wait behind a refused or an
unanswered transfer exits 0 only where its launch also ended the unit and
handed the device back. It exits 1 where that clean-up failed.** This adds a
condition to the decision of 2026-12-31 on the refused planned handoff,
which gave 0 for the refusal alone.

- Reason: the launch exits 1 for each refused open, so the handoff drops
  that exit. It exits 1 as well where the unit stayed or the device did not
  come back, and the drop hid that.
- The launch leaves its word in a `cfg(test)` cell of its thread, as the
  cell's `stop` takes the handoff's rule from one. Reason: another exit
  status would change what every other start command returns.
- The lane's report of a submitted transfer counts as an end by the fault
  only where the tenure gave a fault ahead of it. Reason: a report ahead of
  the tenure's ask would let a later refusal of that ask read as the
  fault's end.
