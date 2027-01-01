# 2027-01-01. The soak's read-back samples the record window where it owes nothing, and leaves a withdrawal it sees there to the close

This adds to one sentence of an entry of
[the decision record](../DECISIONS.md) and leaves the entry in place: the
entry of 2026-12-23 that opens "A soak's receipt opens with the run's line
and ends with a line that states how the run concluded". The bullet quotes
the entry's words and says what holds beside them.

- 2026-12-23: "A key that cannot be read while the record window reads
  closed fails the run `Unrenewed`". That holds, and it is the verdict of a
  pass of the read-back that is blocked. It is no longer the read-back's
  only sample of the window. On the record basis a pass that owes nothing
  and is not blocked, which is the pass that ends the read-back, samples
  the record window before it returns (`read_back` in
  `crates/kestrike/src/soak/mod.rs`). Where that sample reads closed and
  no withdrawal stands behind it, the run fails `Unrenewed`. The sample
  can be the first to see a withdrawal, as a suspend is seen at a reading
  of the serving clock: the pass then records nothing, and the close
  reports the withdrawal as `Withdrawn`, as the entry states for "a
  withdrawal that the close reads at the head of each read-back pass, or
  once more behind the volume's close". The read-back's return is the
  boundary. The close's drain behind it takes no new check of the record
  window, so a window that closes there fails no run by that closure.

Reason: the read-back returned where it owed nothing with no sample of the
window. A run whose record window closed inside the read-back, with each
record it held already whole, recorded no failure, though the soak's help
text says that a run whose record window closed ahead of the read-back's
end fails `Unrenewed`. Three cases of
`crates/kestrike/src/soak/reach_tests.rs` hold the three parts:
`a_window_that_closes_with_the_read_back_s_read_owed_on_a_key_already_whole_ends_the_run_unrenewed`
reads the failure at the read-back's own return,
`a_suspend_that_the_read_back_s_last_sample_is_first_to_see_fails_the_run_withdrawn`
holds the withdrawal, and
`a_window_that_closes_just_behind_the_read_back_s_return_yields_no_unrenewed`
holds the boundary. Limits: every case runs over the simulated device,
and no run on a device stands behind this entry.
