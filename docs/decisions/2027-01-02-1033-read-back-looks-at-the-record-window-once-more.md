# 2027-01-02. The soak's read-back looks at the record window once more ahead of its return

On the record basis the pass that ends the close's read-back, the pass that
owes nothing and is not blocked, samples the record window once more ahead
of its return (`read_back` in `crates/kestrike/src/soak/mod.rs`). Where that
sample reads closed and no withdrawal of the run's authority stands behind
it, the run fails `Unrenewed`. Before this change that pass returned with no
look at the window. This file replaces no entry.

**What the read-back looks at.** The close asks the record window at three
places: at its entry, at a blocked pass of its read-back, and at the pass
that ends the read-back. Each takes one sample (`Soak::sample` in
`crates/kestrike/src/soak/window.rs`). A sample takes no reading of the
serving clock where a withdrawal stands ahead of it, and it asks for a
withdrawal again behind its reading, since a reading can be the first to
see one: a suspend is seen at a reading of the serving clock, which closes
the window and withdraws the authority. Each of the three places records
`Unrenewed` for one answer alone, a window that read closed with no
withdrawal ahead of the reading and none behind it. Where the sample of the
pass that ends the read-back is the first to see a withdrawal, that pass
records no failure, and the close reports the withdrawal. A run on another
basis takes no reading at the three places.

**The standing entry.** The entry of 2026-12-23 in
[the decision record](../DECISIONS.md) that opens "A soak's receipt opens
with the run's line and ends with a line that states how the run concluded"
stays in place as it stands. Two of its clauses name the verdicts of these
checks:

- "A key that cannot be read while the record window reads closed fails
  the run `Unrenewed`"
- "a withdrawal that the close reads at the head of each read-back pass, or
  once more behind the volume's close, fails it `Withdrawn`"

The clause on a withdrawal holds where the check of a blocked pass or of
the close's entry is the first to see one, so that run fails `Withdrawn`.

**Reason.** The pass that ends the read-back returned with no look at the
record window, so a served run whose window ran out behind the close's
entry, with no key left for the read-back to read, recorded no failure for
it. And the checks at the close's entry and at a blocked pass asked for a
withdrawal ahead of their reading alone: where that reading was the first
to see a suspend, they took the window that the suspend closed for one that
no read had renewed and recorded `Unrenewed`, which the `Withdrawn` that the
close records behind it does not replace. The run's failure then named an
unrenewed window where the authority had withdrawn.

**What a caller sees.** No run that failed before this change passes with
it. A run that the sample of the last pass fails `Unrenewed` recorded no
failure at that pass before. A run whose entry check or blocked pass is the
first to see a suspend fails `Withdrawn` where it failed `Unrenewed`.

**The cases,** in `soak::reach_tests`:

- `a_debt_free_last_pass_of_the_read_back_whose_window_has_closed_fails_the_run_unrenewed`
- `a_suspend_that_the_last_pass_of_the_read_back_is_first_to_see_is_left_to_the_close_which_fails_the_run_withdrawn`
- `a_suspend_that_the_close_s_entry_is_first_to_see_fails_the_run_withdrawn`
- `a_suspend_that_a_blocked_pass_of_the_read_back_is_first_to_see_fails_the_run_withdrawn`

**What stays open.** The soak's other wrong verdict on the record window
stands as before: a sound read that a held grant cuts short at the window's
end fails the run `Read`, and a write that a take refuses because the window
has ended fails it `Fill`. This change does nothing for either.
