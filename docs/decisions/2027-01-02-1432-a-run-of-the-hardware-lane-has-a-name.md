# 2027-01-02. A run of the hardware lane has a name that its starter makes once, and the judge credits receipts together only under one name

A run of the hardware lane is what one starter starts: the roles of one
`hardware-lane sweep`, or the sweeps that one caller starts on two hosts,
or one role that is started by hand. The starter makes the run's name
once:

- `hardware-lane sweep` takes it from `--run NAME` and otherwise draws it,
  by the crate's draw of a run's id (`HostClock::invocation` of
  `crates/kestrike-tools/src/kani/run.rs`), the lowercase hexadecimal
  digits of a version 4 UUID from the kernel's random source. A given
  name has the form of an episode name, letters, digits, `.`, `_` and `-`
  behind a letter or a digit (`is_episode_name` of
  `crates/kestrike-tools/src/hardware_lane/constants.rs`).
- The sweep sets the name as `KESTRIKE_HARDWARE_RUN` for each role it
  starts, in the place of whatever that variable held, and reads the
  variable nowhere (`Sweep::admit` and `Sweep::start` of
  `crates/kestrike-tools/src/hardware_run/sweep.rs`).
- A role takes the name from that variable, refuses a value of another
  form as a fault that names it, and draws a name of its own where the
  variable is unset or empty: such a role is its own starter
  (`Execution::run_name` of
  `crates/kestrike-tools/src/hardware_run/role.rs`).

The role gives the name to its observer and to its lane's where it makes
the lane, ahead of its first case (`Execution::new_lane`). From then on
each event the run appends holds the name as the member `run`
(`Observer::of_run` of
`crates/kestrike-tools/src/hardware_host/observer.rs`), the role's `end`
event among them, and the lane writes the line `run: <name>` at the head
of each transcript it makes, ahead of the case's start
(`Lane::start_case` of
`crates/kestrike-tools/src/hardware_run/supervise.rs`). A role that ends
ahead of its first case draws no name, and its `end` event holds none, so
the trees that the recorded rows of the lane's commands hold whole stand
as they stood.

The judge's reads of a run's files
(`crates/kestrike-tools/src/hardware_lane/judge/run_files.rs`) hold four
rules more, each behind the defects that it had before, so a receipt that
those refuse keeps their sentence:

- A receipt whose recorded start and exit events hold more than one name,
  or a name beside none, is refused.
- A transcript of a case whose exit event holds a name opens with the
  line of that name, or its receipt is refused.
- Of two receipts or more whose own files leave no defect, each whose
  first recorded exit event holds no name is refused by the reason that
  its run is not shown, and each whose name another of them does not
  share by the two names.
- A receipt whose events hold no name, as a lane from before this
  decision leaves them, keeps the verdict of its own files where it is
  judged alone, and the judge's credited line then ends
  `; role <role>: its run is not shown`.

What changes for a caller: the judge of before credited two receipts
whose events hold no name together, where every other check passed, and
this judge credits no such pair. A receipt of before that is judged
alone keeps its credit. Who starts the sweeps of two hosts for one run
gives both the same `--run NAME`; two sweeps that are given none draw
two names, and their receipts are not credited together.

Reason: the judge held the receipts of one judgment to one run by the
exit events they record, equal in every member. Two runs whose events
are equal in every member, as the same clock readings behind two boots
of one host give them, were not told apart, and neither was a receipt of
another run that was given this run's events beside its own transcripts.
The module's text said that an owner's receipt of one run and a client's
of another are not credited together, and the code did not hold that for
such runs. A name that the starter draws from the kernel's random source
differs between two runs whatever their clocks read, and the line at a
transcript's head ties the file to the run of the events.

The option and not a variable names a run for two hosts: a variable that
stays exported would name the runs of two days as one. A role that is
started by hand takes the variable, since it has no other word of its
starter.

What stays open:

- Two runs that were handed one name, as two roles started by hand under
  one exported `KESTRIKE_HARDWARE_RUN` or two sweeps given one `--run`,
  and whose recorded events are equal in every member are credited
  together. The judge's module text marks the sentence it does not keep
  there, with the case that plays the input.
- A writer who changes the receipt, the log and the transcripts alike is
  not refused.
- The name tells two runs apart and not two attempts of one role under
  one starter. The `end` event of another attempt is told by the word of
  one role's run, the member `invocation`, which another change brings;
  the judge's comparison of that word between a role's last exit event
  and its `end` event follows it.
