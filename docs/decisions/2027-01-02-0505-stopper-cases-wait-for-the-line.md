# 2027-01-02. On a late host four cases of the stopper give no verdict and run again

Four cases of `crates/kestrike-tools/src/chaos_harness/stopper_tests.rs`
compare a count of lines, which their stand-in's trap wrote, behind a
deadline or a stop wait of the stopper. A host that holds the stand-in
past that time fails them under a right stopper. The four cases and the
stopper do not change. `alone` of `support_tests.rs`, which starts each
case's own process, starts those four beside a witness of the host.

## What `alone` does for the four

The witness is the case's own stand-in under a right stopper's signals:
the cases' shell and trap and the case's own foreground `sleep`, in a
group of its own. The test's outer process starts it, and no stopper
starts or signals it. Once its `ready` stands, `alone` starts the case's
process. A thread sends the stand-in its first SIGTERM at the moment the
case's first is due, and each next one behind the line of the one
before. The witness is in time where every line stands inside the case's
own bound. It is late in two ways alone: its shell lives and `ready`
does not stand in time, or its shell lives and a line comes behind the
bound.

- A first run that passes is a pass, as it is with no witness.
- A run that fails beside a witness that was not late is a verdict. The
  failure stands, with the case's own report and what the witness saw,
  and there is no second run.
- A run that fails beside a late witness gives no verdict: the stand-in
  of a right stopper would have been as late. The case runs again beside
  a new witness, three runs at the most.
- Behind a run with no verdict a pass counts only beside a witness that
  was in time. A pass beside a late witness, or beside one that saw
  nothing, gives no verdict either.
- Three runs with no verdict fail the case, with a line that says what
  the witness saw in each: how long the host held it.
- A witness that did not start, whose shell ended, whose file did not
  read or whose thread unwound was not late. Nothing that goes wrong
  with a witness forgives a failure.

## Each number of the witness is the case's

<!-- figures: bound -->
| Case | Foreground `sleep` | First SIGTERM | SIGTERMs | Every line inside |
| --- | --- | --- | --- | --- |
| `under_an_ignored_sigchld_the_stop_kills_the_group_reads_exit_0_and_keeps_the_action` | 0.05 s, the stand-in's loop | 1 s behind the start, the case's deadline | 1 | 400 ms, the case's stop wait |
| `the_deadline_sends_sigterm_to_the_command_alone_and_later_sigkill_to_its_group` | 0.05 s | 1 s, its deadline | 1 | 400 ms, its stop wait |
| `a_signal_behind_the_deadline_is_the_runs_reason_and_leaves_the_deadline_fired` | 0.05 s | 1 s, its deadline | 2, the deadline's and the signal's | 1,200 ms, its stop wait |
| `each_delivery_sends_one_sigterm_and_the_last_signal_is_the_runs_as_in_the_script` | 0.25 s, the pause of its command | at the start, where its command sends its first signal | 4, one for each delivery | 1,500 ms, its stop wait |

The witness's stand-in has 1 s to set its trap, as the deadline leaves
the stand-in of three of the cases. The rows stand in `WITNESSED` beside
`alone`. The cases hold their numbers as literals, so no check ties a
row to its case: a change of a case's deadline, stop wait or pause has
to change its row, and the comment at the table says so. A case fails
where a name of the table is no case of the file.

## Limits

1. **A stopper that is wrong by chance, in a share of its runs, and that
   fails in the very run in which the host was late for the witness, is
   run again and can pass. At the main branch it is red in that run.**
   No form that forgives a failure reaches the main branch's rate for
   such a stopper: each failure it forgives has to be caught again by a
   later run, which such a stopper can pass. So the limit is the price
   of the whole cure. Behind a run with no verdict, no road leads to a
   pass but a run of the unchanged assertions that passes beside a
   witness in time; for the first run the rule is the one the cases had.
2. A right stopper still fails, with a verdict, where the host is late
   for the stand-in and in time for the witness. The witness's shell is
   another process than the stand-in, and its thread another thread than
   the stopper's. The witness copies the stand-in and not the stopper's
   thread: in the case of four deliveries a stopper whose thread looks
   later than the command's pause finds two deliveries in one look. So
   the change takes from a loaded host's failures those runs alone in
   which the host held the witness as well.
3. On a host that is late in three runs the case is red, with its line.
   A load that stays is late in each run, so under it the change makes
   no case green: it helps where the host is late for a while.
4. The witness's clock starts at the start of the case's process, which
   has to load and reach the case's body, so the witness's first signal
   goes a little ahead of the stopper's.
5. A case that gets no verdict runs up to three times.

## Evidence

Eleven wrong stoppers, planted in a scratch copy of `stopper.rs`, are
red in the same cases as with no witness, each with a verdict and no
second run, and stay red beside a witness planted late. A stopper
planted wrong in its first run alone, beside a witness planted late in
that run, passes: the first limit, shown on purpose. A witness whose
shell is ended from outside beside a wrong stopper leaves the case red
with no second run. A right stopper beside a witness planted late in
every run passes in its first run.
