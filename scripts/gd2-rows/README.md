# The GD-2 day on a stand-in control plane: rows and their expected lines

These scripts run `bash scripts/tool.sh host-stop-controller` and `bash scripts/tool.sh gameday-judge` through
moments of a GD-2 game day against a stand-in for the AWS CLI, and print one normalized line a step.
`expected.txt` holds the lines of this commit's tree with GD-2's six prerequisites read as met.
`expected-readiness.txt` holds the lines of the three days that go on through `readiness judge`.

Every row is the two tools over replies the stand-in makes up and over the held fixture's collections moved to
the wall clock. A row shows what the tools do with those replies and files. It shows nothing of a control
plane, an instance, a fleet or a cache.

## What the rows need

- Linux with `bash`, `jq`, `pgrep`, GNU `date` and `sed`, and `unshare` with user and network namespaces.
- `GD2_TREE`: a checkout whose catalog reads GD-2's prerequisites as met. Apply `gd2-markers-struck.patch`
  there, then build the tools once with `bash scripts/tool.sh host-stop-controller -h`.
- `GD2_WORK`: an empty directory on a disk file system. Each row keeps its day under `GD2_WORK/days/`: the
  operator file, the package, the snapshot, the evidence directory, the stand-in's state and call log, and each
  command's output, error and exit.

`guard.sh` starts every tool in a network namespace that lists `lo` alone, with the metadata service disabled
and an empty credentials file, and `ctl` of `lib.sh` puts the day's stand-in first on `PATH`. The controller
finds `aws` on `PATH`, so these two keep each call on the stand-in.

## Running them

    GD2_TREE=/path/to/checkout GD2_WORK=/path/to/empty/dir bash scripts/gd2-rows/rows.sh >lines.txt
    diff lines.txt scripts/gd2-rows/expected.txt

The run takes about six minutes: the six whole days run side by side through one run window of 300 s.

For the days that go on through `readiness judge`, `GD2_TREE` is a clean checkout of a commit that holds
`gd2-markers-struck-budgets-set.patch` and the pin that `bash scripts/tool.sh readiness pin` then writes into
`verification/readiness/failover.json`. `readiness judge` runs where the tracked files equal their commit, and
it reads GD-2 as blocked while a budget GD-2 names is null.

    GD2_READINESS=1 GD2_TREE=/path/to/that/checkout GD2_WORK=/path/to/empty/dir bash scripts/gd2-rows/rows.sh

## The rows

| Row | The moment |
| --- | --- |
| `r07` | A run aborts on a guardrail behind a shown stop. The target is started. A second `run` follows in a new evidence directory, under the same operator file and approval. |
| `r08` | A run ends at exit 0, the target is started and `restore` records it. A second `run` follows as in `r07`. |
| `r09` | A run ends at exit 0 and the target stays stopped. A second `run` follows as in `r07`. |
| `s03` | An alarm reads `ALARM` at the first read, so the run aborts ahead of the stop request. `restore` and a second `run` on the same directory follow. |
| `r02` | A standby reports unhealthy, so the run aborts on reach ahead of the stop request. A second `run` on the same directory follows, then one in a new evidence directory. |
| `s07` | SIGKILL in the first alarm read, with `roles.json` written. `restore` and a second `run` follow. |
| `s08` | SIGKILL in the second alarm read, with `stop.json` written and the request unsent. `restore` follows. |
| `s09` | SIGKILL while the stop request waits for its reply, the stop in effect. `restore` follows, then the target's start and `restore` again. |
| `s10` | SIGKILL in the observation, the stop shown. `restore` follows. |
| `d1` | A whole day: the target is started 12 s behind the run window's end, then `restore`, `seal` and the judge. |
| `d2` | A whole day: the target is started 15 s behind the run's end, about 20 s behind the stop, then `restore`, `seal` at the window's end and the judge. |
| `d4`, `e4` | The day of `d2` with `restore` left out ahead of `seal`. Behind the judge's record come `restore`, the judge again and a second `seal`. |
| `d7`, `e7` | A whole day with the target left stopped: `seal` and the judge. |
| `g1`, `g2`, `g4` | The days of `d1`, `d2` and `d4` up to the judge's record, each then through `readiness judge`. |

## The files

| File | Use |
| --- | --- |
| `aws` | the stand-in: the controller's five calls, answered from a day's `plane/` directory |
| `guard.sh` | the network namespace and the empty credentials around each start |
| `mkday.sh`, `snap.sh`, `collect.sh` | a day's inputs, snapshot and collections, written from the committed fixtures |
| `lib.sh` | the rows' helpers: a start of the controller or the judge, the normalized lines, the signal |
| `rows.sh`, `receipt.sh` | the rows, and one day's `readiness judge` |
| `expected.txt`, `expected-readiness.txt` | the lines of one run |
| `gd2-markers-struck.patch`, `gd2-markers-struck-budgets-set.patch` | the catalog as the rows need it |
