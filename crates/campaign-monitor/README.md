# campaign-monitor

`campaign-monitor` is a terminal monitor for DST campaigns. It polls
`campaign status`, ranks what needs attention, and keeps a local history so
trends survive restarts. It only reads campaign state. To start a campaign,
see [`campaign-supervisor`](../campaign-supervisor/README.md).

```sh
cargo build --locked --release -p campaign-supervisor -p campaign-monitor
export PATH="$PWD/target/release:$PATH"   # cargo build installs nothing
```

The first package builds `campaign`, the program the monitor calls to read
a state directory (`--state`); reading a supplied snapshot (`--file`) needs
the monitor alone, `cargo build --locked --release -p campaign-monitor`.

## Start watching

```sh
# On the campaign host
campaign-monitor --state /data/dst/state

# From another machine, over ssh (key auth; BatchMode is on)
campaign-monitor --state /data/dst/state --ssh dst-host --campaign '~/bin/campaign'

# A saved snapshot
campaign status --state /data/dst/state > snap.json
campaign-monitor --file snap.json
```

`--campaign` names the `campaign` binary on the host that runs it and
defaults to `campaign` on `PATH`. The monitor pauses 15 seconds between its
automatic reads (`--interval`), a sleep counted, and at least four times the
last read. That floor counts the time awake alone, of the read and of the
pause; a sleep during a read counts in the age of its snapshot. `r` shortens the
pause, and never the floor. The interval runs on the clock that counts from the
start of the monitor's host, goes on while that host sleeps and is set by
nobody: the boot clock on Linux, and `CLOCK_MONOTONIC_RAW` on Apple's systems.
Where both reads of that clock succeed, a step of the wall clock brings no poll
early or late. Where one of them fails, and on any other system, the interval
counts the larger of the time awake and the time by the wall clock, and a step
forward can end it early. The duration that the header shows as `fetch` is
the time awake. The header shows the snapshot age and turns `STALE` when the
next snapshot is overdue. The age counts from the fetch, and as the interval
does: where both reads of that clock succeed, a sleep counts and a step of the
wall clock does not, and else a step forward can raise it. The age is worked out
anew at each draw, from the clocks of the observation shown, so an age that falls
is no mark that a new observation came.
Where a source gives one observation several times with no other between, it
counts from the first of them. Behind a pause it counts from the first of the
reads in a row that gave the snapshot which the resume shows; where that is the
one shown before, its age goes on. For a saved
snapshot it counts from the observation, by the wall clock, where that is longer
ago, so an old file reads as old at the first frame, and as `STALE` where that
age is overdue. Where the terminal is narrow, the header leaves out words and
keeps the counts behind their marks (`!!` critical, `!` warning), the age,
`STALE` and `PAUSED`. Below 60x16
the monitor shows only the severity counts and the worst signal, and ahead
of the first snapshot that it waits, that it holds that one while paused, or
why the fetch failed.

`campaign-monitor --help` lists every option. Useful ones:

| Option | Effect |
| --- | --- |
| `--interval SECONDS` | the normal pause of the automatic reads, a sleep counted; `r` shortens it, and never below four times the last read's time awake |
| `--timeout SECONDS` | kill a snapshot command after this long (default 300) |
| `--history PATH` / `--no-history` | where samples go, one file for each state directory; default `~/.local/state/campaign-monitor/HASH.jsonl` for `--state` |
| `--color never\|16\|256\|truecolor` | override color detection |
| `--ascii` | ASCII glyphs for consoles without Unicode; the whole commands on Findings and in a signal's detail keep their paths. A detail has its control characters replaced, and a title can be cut, so neither is a source for a path or an id |

The warning that the state filesystem fills within a day needs a sample
with free bytes that is at least an hour older than the snapshot. The
detector sees the newest samples of a history, 10,000 at most, and the
current observation normally takes one of the places. Where no sample is
old enough, the monitor gives no forecast and no notice of that. The
forecast holds if both samples were read on one disk and its use goes on at
that rate, as its detail says. A sample holds the free bytes and not the
disk: where the state directory moved to another one, or where state
directories on two disks share one `--history`, it can compare two disks.

While the snapshot's clock runs with the wall clock, a watch of one poll a
second records at most 3,600 samples an hour. Between history resets,
watches that share a history record each stamp at most once; for three that
each see stamps of their own, the most is 10,800. A stamp more than 15
minutes behind the newest one starts the history over, as a clock that
stepped back needs it, and one less far behind is skipped. A `--history` file
that is given with a saved snapshot (`--file`) keeps each older stamp beside the
newer ones, in the order of the stamps, and compares the snapshot with those up
to its own; a stamp that stands is skipped. Without such a file the history of a
`--file` is in memory, and starts over. An older stamp rewrites the history
beside it and renames the new file over it, which takes room and the right to
write in that directory. An append takes the right to write the file itself, and
where a newer stamp could not be appended no older one is taken either: the
`check` ends at 4. A history is bounded: one of 20,000 samples is cut to its
newest 10,000, and an older stamp that would fill it takes the place of another
sample. Where the clock of the host that writes the file stepped back, name a
new `--history`: in one file the samples of both runs of that clock stand among
each other, and a forecast or a `NEW` can come from the other run. At the same
rate of accepted samples per wall second, a slower clock leaves less snapshot
time visible. Poll less often, or split histories with `--history` if the
watches add different stamps.

While a history holds a sample newer than the snapshot, no group reads `NEW`
and there is no forecast, except for a saved snapshot with a `--history`. The
trend of finished attempts ends at the snapshot.

Watches and `check` runs share one default history file when they have the
same home directory and the same source (`--state`, `--ssh` and
`--campaign`) and give neither `--history` nor `--no-history`. The critical
signals for low space and for no free inodes need no history.

## Tabs

| Key | Tab | Shows |
| --- | --- | --- |
| `1` | Overview | campaign facts, finished-attempt trend, outcomes by domain, top signals |
| `2` | Signals | ranked signals (critical, warning, info) and the selected one's detail |
| `3` | Profiles | profile-by-run matrix; each cell is the worst outcome of that run |
| `4` | Jobs | jobs, with the selected job's signals and attempts |
| `5` | Findings | failure groups, with copy-paste replay and dispose commands |

The workload pane of Profiles lists the counts in which variants of one
profile on one build differ, then `bytes`, `no_progress`, `records`,
`same_time` and `turns`, and says how many of these do not fit where at
least one does. The command `campaign status` prints each count of a variant
under `variants`.

A signal's domain says where to look first: `service` (a checked property
failed), `simulator` (the worker or replay disagrees with itself),
`campaign` (supervisor records), `host` (cgroups, watchdog, disk), or
`chaos` (controller interruptions).

A cause, a profile, a campaign, an outcome or a signal's title that a table has
no room for ends in `…`, or in `.` with `--ascii`. In `campaign/run` that mark is
the campaign's. A failure group's kind, a long run number and the first
characters of an id are cut without a mark of their own; the snapshot holds each
whole, the run as `run`. Where the subjects of a signal do not fit, `y` copies
all of them as the screen has them, and refuses where one of them holds a
control character or the whole passes 16 MiB; a `check` reads the source anew
and can find others. On Jobs, `2+/3` says that two attempts are listed of a
history that is not whole, and `?/3` that the history is unavailable. Both count
listed entries, and not runs that are known to have taken place.

`campaign calibrate` runs faulty controls that have to fail, and two of
them end `unsuccessful` where their plant works: `cluster-late-leak` under
`a healed owner kept the resources of finished work`, and
`cluster-version-end` under `a key's version counter reached its end`. So
each of the two is no warning here under its own rule, as a job of class
`control` in the campaign `calibration` whose row says nothing else, and a
control that fails in two ways in two runs is no seed change, unless one of the
runs was inconclusive. Every other control that ended `unsuccessful` keeps its
warning where no finding covers that attempt, as one whose plant met no check
or took no effect does, and so does a control that passed in one run and failed
in another. Runs are compared once they are settled, without those that an
interruption or an admitted count ended and those that are held. Silence here
is no verdict of a calibration, also where a control passed in each of its
runs: `calibrate` alone gives it.

For a contrast that the monitor shows, among the runs that count above, the title
says what the seeds tell of it. Such a contrast is between two outcomes or more of
one profile in one campaign, on one build and with equal counts. Its title reads
`changes outcome with the seed` only where two outcomes lie under two seeds. A
seed that has two outcomes comes ahead of that, also where a third outcome lies
under another seed: the title names that seed with its runs. The seed is then not
what differs, and the monitor names no cause: it compares neither the input of a
target nor the host nor the form of a fork. A run whose row holds no seed counts
for neither, and where the other runs have a seed for fewer than two outcomes the
title says that a run lacks its seed.

A contrast of a control's runs alone keeps titles of its own, and a seed of two
outcomes stands in its detail. Two failures of a control are no contrast that the
monitor shows.

On Jobs, an attempt whose row holds its name shows the directory of its
artifacts, and a held entry shows where the record of its id belongs, if the pane
has room for that beside the id. Both are for a whole id, where the current layout
keeps it: they are not looked up, and a snapshot saved from a state of another
layout does not say so. What is held can be another entry of that id, as a
manifest or a stray file, and an id can have no record.

The warning that jobs are unsettled and no controller runs reads the same
for a queue that nobody started and for one that a limit of `dispatch`
stopped, where a new start ends at once. The monitor does not tell the two
apart: the warning's detail sends its reader to the report of the window
that ended, to its `state` first, since `paused` also keeps a limit that
cleared, and puts the start last. Where a controller runs, or the snapshot
does not know, the warning that jobs wait and nothing runs comes ten minutes
behind the last finish. A finish dated more than ten minutes past the
snapshot, as a clock that stepped back can leave it, does not count; the ten
minutes are a tolerance and prove no step.

`campaign status` joins findings that hold no failure identity into one
failure group where their records name one build: `panic` findings at one
source location, and `watchdog` findings of one profile. A `panic` finding
whose reason names no such location, and a finding whose record names no
build, keep a group of their own. The signal of a joined `panic` group is
titled `panic at <place>`, and its detail names the build and quotes the
line of the group's first run, `the run panicked at <place>: <payload>`;
the detail of a joined `watchdog` group names the build and quotes its
first run's line. The Findings tab shows that line for both. A group of
one place in two builds reads as two groups, each `NEW` by itself.

A group reads `NEW` while the newest history sample at least an hour older
than the snapshot lacks it, for each reader of one history alike. Where no
sample is that old, the oldest one counts; with no earlier sample nothing
reads `NEW`. The hour lies between the stamps of the snapshots and is no
promise of an hour on screen: a gap in the samples and a snapshot that comes
again make it longer, and a reset and a full history that reaches back less
than an hour make it shorter. A group also reads `NEW` where the last sample
ahead of the snapshot lacks it, so one that was resolved and fails again within
the hour reads so in the first snapshot behind its return.

A sample holds a group only while one of its findings is unresolved, so a
group that was resolved in a sample compared and fails again reads `NEW`.
Those are two earlier samples of the history: a group that was resolved and
came back between two samples can get no `NEW`.
A failure identity names no build: a rule that fails again on the build of
its fix joins the group of the old failure. The Findings tab therefore names
builds, by the first twelve digits: they stand on the first members that fit
beside the row kept for the remainder, and as many of the members behind them
as still fit stand without builds.

The history key of a joined group names its build with its place or its
profile, so a group that an earlier sample keyed by its first finding
reads `NEW` like one that came since. A row that lacks its place or its
profile, or whose build with that text passes 512 bytes, is keyed by its
first finding, as a group with no join is. A monitor built before the join
reads a joined group by its first finding and words it as one failure
identity, so upgrade the monitor no later than the supervisor whose status
it reads.

## Keys

Press `?` for the full list on the current tab.

| Key | Action |
| --- | --- |
| `j` `k`, `^d` `^u`, `gg` `G` | move, half screen, first and last row |
| `Tab` `S-Tab` | next, previous tab |
| `/`, `n` `N` | search; next, previous match |
| `Enter` | open the selected profile, signal, or failure group as a job list |
| `^o` | back |
| `Esc` | clear the search, then the drill-down |
| `f` | Jobs: cycle the filter (problems, all, unsettled) |
| `h` `l` | Profiles: older, newer runs |
| `y` | ask the terminal to copy (see below) |
| `r` | ask for a snapshot; it keeps the wait of four times the last fetch, and two presses can become one fetch |
| `p` | pause; snapshots are still fetched and shown on resume. `other held` in the header says that another observation waits, or the same one with another fact or signal in it |
| `q` | quit |

`y` copies with OSC 52, so it works over ssh in terminals that support it.
The monitor asks and gets no answer: a terminal that ignores the request
leaves the clipboard as it was. What it asks for is from the snapshot that
the last frame showed, also where a newer one has come since. It copies the
job id on Jobs, the profile name on Profiles, the signal's subjects on
Signals, and the replay command for the target finding on Findings.

## Triage from the monitor

1. Open Findings (`5`) and select a failure group.
2. Press `y` to copy its replay command:
   `campaign triage --state … --cgroup-root "${CAMPAIGN_CGROUP_ROOT:?}" --from-run <id> --step replay`.
   It names the first finding of the group that is still open, and the first of
   all where none is. Ahead of a replay or a disposition, hold it against
   `campaign status`: the group, the raw `id` of its finding, the last
   disposition, and `triage.reason` and `triage.latest`. Take no other finding
   and no resolved one in the place of the one you mean; where two ids read
   alike, the pane can show such a one as its target. The list starts with the
   target, with as many others as fit, and a pane can be too short for any.
   `waiting` is no result of a replay, and neither are `none`, `pending`, `held`
   and `stalled`.
3. Run it in the delegated shell on the campaign host once `dispatch` has
   exited; `triage` needs the state directory's lock.
4. Record the decision with the `dispose` command the pane shows. A group is
   a critical signal until each of its findings is disposed `resolved`.

## Scripted checks

`check` fetches one snapshot, prints its signals, and exits by the worst
one. Use it in cron or CI.

```sh
campaign-monitor check --state /data/dst/state          # text
campaign-monitor check --state /data/dst/state --json   # one JSON object
```

A `check` that runs less often than once an hour beside an open watch can
miss the time in which a failure group reads `NEW`, since both share one
history. With a `--history` of its own it compares with its own runs alone,
by the same rule: the newest at least an hour older, else the oldest, and the
last one.

| Exit | Meaning |
| --- | --- |
| 0 | nothing above info |
| 1 | a warning |
| 2 | a critical signal |
| 3 | the snapshot failed |
| 4 | the history file is unusable |
| 5 | `watch` lost its terminal or poller |
| 6 | standard output refused the help text, or the report of a `check` that would otherwise exit 0 |
| 64 | usage error |
| 128 + signal | `watch` stopped by `SIGHUP` (129), `SIGINT` (130) or `SIGTERM` (143) |
