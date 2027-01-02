# 2027-01-02. The build record's writer takes its compiler from the recorded commit

`build-record write` gives each start of Cargo the toolchain that `STABLE`
of `.github/workflows/agent-checks.yml` pins in the commit that the record
will name. This amends the entry of 2026-12-30 under "Failover rollout" in
[Decisions](../DECISIONS.md) that opens "The tool `build-record write` makes
one release build of the seven programs a release ships" (BUILD-RECORD).
Four choices, each with its reason:

1. **The pin is the commit's and not the disk's.** The tool reads the file at
   the root of the commit's tree, with replacement refs off and with no
   filter, and gives the pin to Cargo's configuration read and to each build
   as `RUSTUP_TOOLCHAIN`. It finds the pin by the launcher's rule, by the one
   reader of it that the chaos digests take too. It refuses a commit that
   holds no such file, or a link or a directory there, and a file that pins no
   single toolchain.
   Reason: with no variable set, rustup took an override or its default, so a
   release could come from a compiler under which no lane ran. The record
   names the commit as the source, and the file on the disk can hold another
   pin while Git's status reads clean.
2. **Another `RUSTUP_TOOLCHAIN` of the caller is refused and not overridden.**
   After the initial clean-commit and pin checks the run ends at status 2
   ahead of any start of Cargo by the tool, with a line that names the variable
   and the workflow's path and no byte of the file. Reason: a
   caller who names a toolchain wants that one, and a release built with
   another in silence would be a surprise whichever of the two the tool took.
3. **What Cargo said of a build that it ended with an error is kept** in
   `cargo-PACKAGE.txt` of the run's directory. The run attempts an exclusive
   0600-at-most save; the diagnostic distinguishes saved, existing entry
   untouched, creation failure, possibly partial write, and a close whose
   error leaves it open whether the file is whole. Reason: the run
   dropped both of Cargo's
   streams, and a second build in another directory, which the line advised,
   passes where the run's own directory was the cause. The output goes into a
   file and into no line, since a build script can print what a line should
   not carry.
4. **The checkout is read a third time.** Before this change the writer read it
   behind Cargo's configuration read and again behind the builds. The pin comes
   from the commit and goes to the configuration read too, so a read at the
   start joins the two, and the one behind the configuration read stays ahead of
   the directory's making. Reason: the configuration read starts a program in
   the checkout, and in a layout that read the checkout at the start and behind
   the builds alone, a tracked file that changed there and was put back by a
   build would pass both.

   One refusal changes its place with this. A checkout that differs, beside a
   key of Cargo's configuration that shapes a build, ends the run at status 1
   with the file's name and starts no Cargo. Before this change it ended at
   status 2 with the key and started no Git. The run is refused both ways.
   Reason: the configuration is read under the commit's pin, so Git has to
   answer ahead of it. A shaping variable, which needs no program to be read,
   is still refused ahead of Git.

Choice (3) of the amended entry says that the two reads of the revision are
made "ahead of the builds and again behind them". They are made ahead of
Cargo's configuration read, again behind it, and again behind the builds.
Pin selection and caller mismatch extend choice (3); log retention adds
failure handling to the builds in choices (1) and (2), which did not specify
diagnostic retention. The later amendments to (5) and (6) stand.
Every other word of that entry stands. Of its limits, the record still names
no toolchain: it names the commit whose pin the tool gave to rustup, and a
`cargo` that is not rustup's need not honor the variable. The limit by which
the writer "waits for Cargo and for each output with no limit of its own"
speaks of the three builds and the outputs: Cargo's configuration read has a
time limit, 60 seconds.
