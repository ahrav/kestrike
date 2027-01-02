# Simulation hosts

Read this before you prepare, run or change a simulation host, the
publisher, the watch host or the [fuzz host](#fuzz-host), or change
`crates/sim-host`. A simulation host is an EC2
instance whose `sim-host run` service sweeps simulation seeds with
`campaign` around the clock. The hosts of one S3 bucket share its
assignment and no coordinator: one publisher stores each build of
`verified` once, and every host fetches the assigned build, sweeps it under its own campaign name,
confirms new suspects beside the sweep, uploads its roots' snapshots and
keeps a health record that `sim-host status` reads. Each bucket's
watch host runs `sim-host watch`, which keeps the last report in the bucket and stores an
event for each new failure, each cycle in which a host alert opens, and
each UTC day.

## Host contract

Every simulation host and the publisher meet all of these. The watch host
meets the pinned image, the `aws` CLI and the role items; it reads no
instance id, runs no `campaign` and keeps its state on any local mount. The
[fuzz host](#fuzz-host) meets the kernel, cgroup-v2, systemd and
filesystem items on an aarch64 instance and image of its own.

- An On-Demand x86_64 EC2 instance whose instance metadata service answers
  IMDSv2 requests. `sim-host run` and `sim-host check` refuse a host with
  no instance id; the id is part of every root's campaign name. The
  service leaves `SIM_HOST_METADATA` unset; that variable names another
  metadata address as `host:port` and exists for the host tests, and
  `check` prints the address it read as `metadata`.
- Linux 5.14 or later, with the cgroup-v2 hierarchy mounted at
  `/sys/fs/cgroup` and systemd 247 or later.
- The state directory, which holds the sweep roots and the builds, on a
  read-write xfs mount or a journaled ext4 mount (`data=ordered` or
  `data=journal`, barriers on), as the
  [supervisor's host requirements](../../crates/campaign-supervisor/README.md#host-requirements)
  state for every `campaign` directory.
- One pinned machine image for every host, the publisher and the watch
  host. An archive
  pins the host's program interpreter by digest, so a host of another
  image cannot run an archive built on the publisher.
- AWS CLI version 2 with `put-object --if-none-match`, and GNU `tar`, on
  `PATH`. The publisher also needs `git`, the Rust toolchain and the
  native SPDK that step 3 of [Prepare the publisher](#prepare-the-publisher)
  installs. The
  watch's unit sets no `PATH`, so `aws` sits in a directory of systemd's
  default `PATH`, such as `/usr/local/bin` or `/usr/bin`.
- An instance role with the [access](#access) its kind needs.

## The bucket

`sim-host` reaches the bucket through the `aws` CLI. Every object is
written with a SHA-256 checksum, and a whole-object download checks it.

| Key | Written by | Holds |
| --- | --- | --- |
| `builds/<build>/archive.tar` | publisher, once | the archive from `campaign sim archive`, as an uncompressed tar of its directory in the GNU format (`tar --format=gnu`); `<build>` is the SHA-256 of the archive's `build` record |
| `builds/<build>/campaign` | publisher, once | the `campaign` binary built from the same commit |
| `commits/<sha>.json` | publisher, once | `{"format": 1, "commit", "build", "campaign"}`: the build commit `<sha>` produced and the SHA-256 of its `campaign` binary |
| `current.json` | publisher | a copy of the commit record to sweep |
| `publisher.json` | publisher | `{"format": 1, "written", "interval", "head", "outcome", "reason"}`: [the publisher's record](#prepare-the-publisher) of its running pass or of how its last pass ended |
| `assignment.json` | operator | [the assignment](#the-assignment) |
| `roots/<campaign>/suspects.jsonl` | the runner that created the root | the root's suspect list up to its last complete line |
| `roots/<campaign>/findings.json` | the same runner | `campaign findings` for the root's `confirm/state` |
| `roots/<campaign>/status.json` | the same runner | the envelope of the root's `sweep-status` output, written after the two lists it summarizes |
| `hosts/<instance-id>/health.json` | that instance's runner | the runner's [health record](#health-and-status), byte for byte |
| `reports/latest.json` | watch | `{"document", "interval", "previous_seconds", "seconds", "written"}`: the last cycle's report document, the watch's `--interval`, the whole seconds of the cycle the watch completed before it (`null` until one completed since the watch started), the cycle's seconds from its start to just before this put, and the Unix second it was written |
| `events/failure-<id>.json` | watch, once | [a failure record](#failure-records) |
| `events/hosts-<unix seconds>.json` | watch, once | [a host event](#host-events) |
| `events/digest-<yyyy-mm-dd>.json` | watch, once | [the day's summary](#the-daily-summary) |

The `status.json` envelope holds `format`, `build`, `host` (the instance
id), `campaign`, `stint`, `stint_seconds` (the assigned stint length,
`null` when the runner holds no assignment), `written` (Unix seconds),
`cpu_usec` and `capacity_usec` (the root's summed sweep CPU and CPU
capacity), `confirmed` (the count in the root's `confirm/confirmed` as
the snapshot read it, 0 for a root no `confirm` has counted), `commit`
(the commit id of the build's commit record), and `sweep_status`, the
output of `campaign sweep-status`. A runner of an earlier binary stored
an envelope without `confirmed` and `commit`; `report` prints `unknown`
for both and raises no flag for it. The snapshot's digest covers
`confirmed` and `commit`, so a runner that stores them for the first time
uploads each of its roots' three objects once more, at the next pass over a
root whose digest changed. A
root that no `confirm` has read stores
`{"findings":[],"release_blockers":[]}` as its findings. When
`sweep-status` or `findings` fails, or a root's count, list or binary
cannot be read or checked, the runner stores nothing for that root in
that pass and names the cause under `upload_error`, so the stored objects
stay as the last successful upload left them.

### Access

| Host kind | Read | Write |
| --- | --- | --- |
| publisher | `builds/`, `commits/`, `current.json` | `builds/`, `commits/`, `current.json`, `publisher.json` |
| sweeping host | `builds/`, `commits/`, `current.json`, `assignment.json`, and its own `roots/<name>.<instance-id>.*` | its own `roots/<name>.<instance-id>.*` and its own `hosts/<instance-id>/` |
| watch | lists the bucket; `roots/`, `hosts/`, and `events/` to read back a host event it finds present | `reports/`, `events/` |
| operator | everything | `assignment.json`; deletes `hosts/<instance-id>/health.json` to retire a host, `publisher.json` to retire a publisher and `reports/latest.json` to retire a watch |

A role that runs `report` lists the bucket and reads `roots/`, `hosts/`,
`publisher.json` and `reports/latest.json`. Grant the publisher's role
`s3:PutObject` on `publisher.json`, and each role that runs `report`
`s3:GetObject` on `publisher.json` and `reports/latest.json`, before the
binary that stores or reads the records starts. A denied read of either
record ends `report` with exit 3 and no document. A denied put of the
publisher's record is printed by the publisher and leaves the bucket
without a record, which `report` prints as `unknown`.

Reads need `s3:GetObject`; the runner's check of its stored objects is a
`head-object` with checksum mode, which needs `s3:GetObject` on its own
roots. Writes need `s3:PutObject`; nothing in `sim-host` deletes an
object. The operator's retirement of a host needs `s3:DeleteObject` on
`hosts/<instance-id>/health.json`, of a publisher on
`publisher.json` and of a watch on `reports/latest.json`, granted to
the operator alone. Grant
`s3:ListBucket` on the bucket ARN with no `s3:prefix` condition, so a
missing object answers `NoSuchKey` instead of `AccessDenied`: the
publisher depends on that answer for `commits/<sha>.json` and
`current.json`, a sweeping host for its own stored objects, and the watch
and `report` for root objects a listing shows absent or empty. A bucket
encrypted with SSE-KMS also needs `kms:Decrypt` for every read and
`kms:GenerateDataKey` for every write on its key.

A second `sim-host run` of an instance exits before its first store
call, as [a stint](#a-stint) describes, so one runner process at a time
writes `hosts/<instance-id>/`. The [profile probe](#the-profile-probe)
reads the host's own `builds/` and makes no store call.

## Prepare a host

Run these steps once per host, as root unless a step says otherwise.

1. Create the unprivileged user and its state directory on the xfs or
   ext4 mount, and a directory for the pinned checkout that `sim` owns:

   ```sh
   useradd --system --create-home sim
   install -d -o sim -g sim -m 0700 /data/sim-host
   install -d -o sim -g sim -m 0700 /data/sim-host-src
   ```

2. As `sim`, with the pinned Rust toolchain on its `PATH`, check out the
   pinned revision into `/data/sim-host-src` and build `sim-host` there.
   Then, as root, install it. The runner takes `campaign` from each build
   it fetches.

   ```sh
   # as sim, in /data/sim-host-src
   cargo build --release -p sim-host
   # as root
   install -m 0755 /data/sim-host-src/target/release/sim-host /usr/local/bin/
   ```

3. With the operator's credentials, store `assignment.json` in the bucket
   as [the assignment](#the-assignment) describes, unless it is there.
   `check` reads it; `run` also needs the publisher's `current.json`.

4. Install the unit from `crates/sim-host/sim-host.service` with the
   bucket's name in place of `SIM_BUCKET`, run the check in a transient
   unit beside it, and start the unit:

   ```sh
   sed "s/SIM_BUCKET/$BUCKET/" /data/sim-host-src/crates/sim-host/sim-host.service \
     > /etc/systemd/system/sim-host.service
   systemctl daemon-reload
   systemd-run --wait --pipe --uid sim -p Delegate=yes \
     /usr/local/bin/sim-host check --bucket "$BUCKET" --confirm-slots 1 --system-cores 0
   systemctl enable --now sim-host.service
   ```

   `check` must exit 0 before the unit is enabled. Give it the same
   `--confirm-slots` and `--system-cores` as the unit's `ExecStart`. The
   transient unit shares the slice and its ancestors with
   `sim-host.service`, so `check` reads their limits; it does not read
   settings made on `sim-host.service` alone, which therefore sets no
   `CPUQuota=`, `MemoryMax=` or `TasksMax=` limit. Run `check` again after
   a change to the assignment's `memory`, `--confirm-slots` or
   `--system-cores`. `run` checks the memory partition again before every
   sweep, with its own `--system-memory`, and records phase `blocked` for
   an assignment whose workers, confirmation and system reserve pass
   `MemTotal`.

### Prepare the publisher

The publisher is one host and the one writer of `builds/`, `commits/`
and `current.json`. `sim-host publish` locks `publisher.lock` in its
state directory and exits 2 while another publisher holds it; give each
publisher its own checkout as well, since the lock covers only the state
directory.

1. Create the user as in step 1 above, and the publisher's directory:

   ```sh
   install -d -o sim -g sim -m 0700 /data/sim-publish
   ```

2. As `sim`, install the pinned Rust toolchain under `/home/sim/.cargo`
   (the unit's `PATH` starts with `/home/sim/.cargo/bin`), clone the
   repository to `/data/sim-publish/checkout`, leave it clean, and build
   and install `sim-host` as in step 2 above. Set `origin` to this
   repository. If the checkout needs credentials, give `sim` read access
   to this repository alone.

3. Install the native SPDK, which the worker of each archive links:
   `campaign sim archive` builds it, while `sim-host` and `campaign` build
   without it, so its absence shows first as a failed `archive` step and, at
   the third, as a refused head. Build it as
   `sim` from a second checkout, clean and in a directory of its own, at the
   commit that `verified` names:
   `crates/spdk-sys/native/install.sh build PREFIX`, as the
   [root README](../../README.md) describes with what the host needs for
   it. The command ends by writing the install's lineage into a tracked
   file of the checkout it ran from, and the publisher refuses a dirty
   checkout, so it is not run from `/data/sim-publish/checkout`. `PREFIX`
   is absent or an empty directory, which `/usr/local` is not. For such a
   prefix add a drop-in to `sim-host-publish.service`, whose unit file sets
   `PATH` alone, with
   `Environment=SPDK_PKG_CONFIG_PATH=PREFIX/lib/pkgconfig`; the build reads
   `/usr/local/lib/pkgconfig` where the variable is unset. Write down the
   forty digits of the second checkout's commit and the `PREFIX` with the
   host's records. The install is for the publisher's own CPU, so the hosts
   that run its archives have to be of that kind too.

4. Install `crates/sim-host/sim-host-publish.service` with the bucket's
   name in place of `SIM_BUCKET`, run `systemctl daemon-reload`, and
   enable and start it with `systemctl enable --now sim-host-publish.service`.

The publisher builds each new head by itself, with the install of step 3
and the toolchain that is the default of `sim`, and compares neither with
what the head asks for. A head can change the patches of
`crates/spdk-sys/native/patches`, or `STABLE` in
`.github/workflows/agent-checks.yml`, the compiler that the gate builds
with. An install that lacks one of eight of the patches refuses each head
from then on. One that lacks one of the other four, `0008` to `0011`, is
linked with a warning that no log of the publisher holds, since the
archive build is a debug build and the publisher passes on what a build
step wrote only where the step failed. A worker that another compiler
built is published as any other. So take the steps below once a merge that
touched either path has reached `verified`, and where a head is refused for
either. `BUILT` stands for the commit that step 3 wrote down. Look at the
end of each command. Ahead of the switch in step 5 the first one that fails
ends the procedure, and the unit's old drop-in stays as it is. Where step 4
has changed the default compiler by then, put the recorded one back as `sim`
before this try ends, with `rustup default none` where there was none: the next
try would take the changed one for the one that last ran. Step 6 says
what to do where one fails behind the switch.

1. Stop the unit, as root: `systemctl stop sim-host-publish.service`.
2. As `sim` in the second checkout of step 3, fetch the branch and take its
   commit once. The branch can advance meanwhile, so each later step names
   these digits:

   ```sh
   git fetch --quiet origin verified &&
     TARGET=$(git rev-parse --verify 'FETCH_HEAD^{commit}') && echo "$TARGET"
   ```

3. Compare, in the same shell. Where nobody knows the commit of the install,
   leave the lines up to `fi` out and build a new one in step 5:

   ```sh
   if git diff --quiet BUILT "$TARGET" -- crates/spdk-sys/native/patches; then
     echo "patches: exit 0"
   else
     echo "patches: exit $?"
   fi
   WORK=$(mktemp -d) &&
     git show "$TARGET:.github/workflows/agent-checks.yml" > "$WORK/workflow.yml"
   echo "workflow: exit $?"
   PIN=$(sed -n 's/^ *STABLE: "\(.*\)"$/\1/p' "$WORK/workflow.yml") &&
     [ -n "$PIN" ] && [ "$(printf '%s\n' "$PIN" | wc -l)" -eq 1 ]
   echo "pin: exit $? $PIN"
   (cd /data/sim-publish/checkout &&
     env -u RUSTUP_TOOLCHAIN /home/sim/.cargo/bin/rustc --version)
   echo "compiler: exit $?"
   ```

   The patches are equal at `patches: exit 0` and different at
   `patches: exit 1`. Any other exit there, and one of the other lines
   that is not 0, is a command that failed. `pin: exit 0` names the version
   that the head asks for; a filter that failed, no pin and two of them give
   another exit there. The compilers agree where `rustc` names
   that version. The directory `$WORK` holds the one file: remove both once
   the pin is read, also where the procedure ends here. Where both agree, go
   on at step 6.
4. Write down first what `rustup default` names as `sim`, or that there is
   none: the way back needs it. Where the compilers differ, run
   `rustup toolchain install VERSION --profile minimal` and
   `rustup default VERSION` as `sim`, with the version of the workflow. This
   comes ahead of step 5, whose command builds a tool with the toolchain that
   its own checkout pins.
5. Where the patches differ, or the install's commit is not known, build the
   install again as `sim`, from a checkout that holds the head's commit and
   nothing else. `NATIVE` is a new **absolute** path for each try; put it as
   one quoted word in both commands. `PREFIX` is a new absolute name of letters,
   digits, `/`, `.`, `_` and `-` alone, and the first line looks that nothing
   stands there:

   ```sh
   [ ! -e PREFIX ] && [ ! -L PREFIX ] &&
     git worktree add --detach NATIVE "$TARGET" &&
     cd NATIVE && crates/spdk-sys/native/install.sh build PREFIX
   echo "install: exit $?"
   ```

   The checkout is a new one because the command applies each patch file
   that it finds, also one that no commit holds.
   Only behind `install: exit 0` go on: until the switch the unit builds with
   the old install. As root, save the text of the unit's drop-in in a file
   outside every directory that systemd reads. Then name the new
   `PREFIX/lib/pkgconfig` in the drop-in itself and run
   `systemctl daemon-reload`.
6. Start the unit and read the settings in force with
   `systemctl show --property=Environment sim-host-publish.service`. Where
   step 5 switched the install, they name the new `PREFIX`. Where the reload,
   the start or that read fails, this renewal goes back. A prefix that is not
   the expected one is a failed read. Then stop the unit and wait until it is
   inactive, and put back what this renewal changed: the saved drop-in, and
   the default compiler of before. That one is the default of `sim`, so set it
   as `sim`, and to none where there was none: root has a default of its own.
   Reload, start it again and read: it has to name the `PREFIX` of before.
   **The renewal has then ended:** the commit and the `PREFIX` that were
   written down stay, with the failed try beside them. If any part of the way
   back fails, stop the unit again, wait until it is inactive and report the
   failure. If inactivity cannot be confirmed, report that too.

   Only where the unit runs with an install of step 5, write its commit and
   its `PREFIX` down in place of the old ones, as not yet verified. Where the
   two cannot be recorded together, go back in the same way: the host's record
   would name the old install while the new one runs. A unit
   that starts over a head that is stored already gives `current` in
   `publisher.json`. That shows that the unit runs, and nothing of the new
   install or compiler. The proof is the first archive of a later head: its
   report in the journal, with `"published":true` and the `build`, and the
   compiler in the build's own record, `.record.provenance.toolchain` of the
   file `archive/build` in `builds/<build>/archive.tar`. Take the first report
   with `"published":true` and a `build` behind this start, and no earlier
   line. That shows the compiler. It does not show the patches. For a new
   install those rest on `install: exit 0` of step 5; where step 5 was passed
   over, the install was kept and step 3 compared two trees of patches.
   Hold what the build's record has besides against the reported `head`: the
   pin of that head's own workflow against the compiler, the patches of that
   head against those of the install's commit, as in step 3, and
   `.record.provenance.environment.SPDK_PKG_CONFIG_PATH` against the
   `PREFIX/lib/pkgconfig` that step 5 switched to. Where one of the three
   differs, the renewal is not verified. Where one cannot be read, write down
   "published; compiler checked; native inputs not verified".

**What these steps do not hold.** The comparison of step 3 is one of two
trees of patches and not of the install: a drop-in that names another
`PREFIX` than the one written down, or an install that lost a file, reads as
equal. The default of step 4 is not always what the unit builds with: a
toolchain that is set for `/data/sim-publish/checkout`, as by
`rustup override`, or in the unit's environment wins over it. And `verified`
can move between the comparison and the start, so the first head that the
unit builds can ask for other patches or another compiler than `$TARGET`.

Builds that were published in between keep their commit records: the new
install and the new compiler show in the next head alone.

The publisher fetches [the verified branch](ci.md#the-verified-branch)
into `refs/remotes/origin/verified` at the start of each pass. It relies
on the build lead to check the worker record. It cannot detect a mistaken
advance of that branch. It waits `--interval` seconds between passes.
If the branch is missing or the fetch or lookup fails, the pass fails before
building or changing `current.json`. The next pass fetches again. For a head
with no `commits/<sha>.json` it checks the head out detached, builds
`campaign` with `cargo build --locked --release -p campaign-supervisor`, runs
`campaign sim archive` with `CARGO_PROFILE_DEV_OPT_LEVEL=3` (optimized,
debug assertions on), stores the archive and the binary, writes the
commit record and then replaces `current.json`. A write that finds its
object present keeps the stored object, and the commit record names the
stored binary's SHA-256 from its header. A stored commit record whose
`commit` is not the head is reported and promotes nothing. `git` waits at
most 600 seconds and each build step at most four hours.

The publisher keeps its record at `publisher.json`: `format` (1),
`written` (Unix seconds), `interval` (its `--interval`), `head` (the
head of `verified` the pass resolved, `null` until it has), `outcome` and
`reason`. A pass ends with one put of the record, whose `outcome` is
`published` for a head it built and stored, `current` for a head whose
commit record was stored already, `refused` for a head that publishes
nothing, with the cause as its `reason`, `skipped` for a pass that leaves
such a head alone, with the reason of its refusal, and `failed` for a
pass that a failed step ended, with the error. The other outcomes hold a
`reason` of `null`. While a pass runs, a helper thread puts the record
with the `outcome` `running` and the pass's step as its `reason`,
`fetch`, `build`, `archive` or `upload`. Its first put holds the step
`fetch` and a `head` of `null`, the pass as it starts. Each later put
follows `--interval` seconds after the put before it returned and holds
the step and the head of that moment. The pass ends the helper and joins
it before its own put. Each put is one `aws` call, which can retry
inside the store's 120-second wait for a put: a put that fails is
printed and the loop goes on, so the bucket keeps the record of the last
put that succeeded, and a pass whose own put failed reads `running` until
a later put succeeds. A pass whose helper thread cannot start stores no
`running` record. The publisher checks for a stop request before each
put and starts none once it has seen one, so a stopped publisher's last
record ages.

`report` reads the record the bucket holds. It flags one that is older
than twice its `interval` plus 120 seconds, the store's wait for one put.
The age runs from the second a record was built to the return of the next
put that succeeds: the local write of each of the two records, their two
puts and one `--interval` between them. A running publisher whose puts
succeed passes the bound where those writes and puts together take more
than its `--interval` plus 120 seconds. The publisher's waits count on
its monotonic clock, `written` is its wall clock's second, and the age is
taken against the wall clock of the host that runs `report`. A publisher
whose clock trails the reporter's reads older by that much and can be
flagged while it runs, and one whose clock leads reads younger, up to the
300 seconds past which its record reads `missing`. The publisher's unit
starts after `time-sync.target`, as the watch's does, which orders the
start alone. A put that the store's wait or a stop request ends is killed
on the publisher's host and can still reach the bucket behind the record
of a later put, so the order of a pass's records holds for the puts whose
result the publisher saw.

The record is one key of the bucket: two publishers on one bucket replace
each other's record. A copy of the last record the publisher wrote stands
at `publisher.json` in its state directory. A bucket that holds no record,
as under a publisher of an earlier binary, prints the publisher as
`unknown` with no flag. A record stays in the bucket when its publisher
stops, is retired or is replaced by an earlier binary, and `report` keeps
flagging it: a `refused`, `skipped` or `failed` one at once, any other
once it passes its bound. To retire a publisher, stop and disable its
unit; to return it to an earlier binary, stop it. In both cases then
delete `publisher.json` from the bucket. A put
the publisher sent before it stopped can store the record again, so read
the key once more after the store's 120-second wait for a put, and
delete a record that returned.

The publisher removes `target/release/campaign` as one file before it
builds; a directory at that path stays and fails the interval. A dirty
checkout, a `cargo build` that exits with a code or that exits 0 and
writes no `target/release/campaign`, a `campaign sim archive` that exits
with any code but 4 or 5, an archive whose build record's
`record.provenance` does not name the head as its `revision` with `dirty`
false and `untracked` 0, and an `archive.tar` past 5,000,000,000 bytes or a
binary past 4 GiB publish nothing. A full disk, a failed download and a
compiler that the kernel ended give the two build steps the same exits as a
head that does not build. So the publisher counts such an exit of either step
for the head: the first two end their pass as `failed`, with the reason, and
the next pass tries the head again. The third, and each other cause at once,
ends its pass as `refused`, and the publisher skips that head on
later passes, for as long as the same process goes on seeing it. Of a build
step that failed, the `reason` holds the first
three lines in which Cargo or a build script names an error or its cause,
and the step's last line; the unit's log, `journalctl -u sim-host-publish`,
holds the last 64 KiB of what the step wrote to standard error. A build
script's own words can stand in both, and the record is read by everyone
who reads the bucket. So of a URL both hold the scheme and the host, with
`/...` for everything behind it, or the scheme alone where the host cannot
be told. Each word is judged by itself. Without `:/`, a word is left out where
it holds an `@` and a `:` other than at its very end. A word with `:/`
is treated as a URL, also where it is a path. That holds for what Git says
too, and `...` stands for a word that is left out. What was cut cannot be read
back from the record. Look at the Git, Cargo or archive step that failed, on
the publisher, where only you read its output; another run need not fail the
same way. Words end at white space, so a piece that white space has cut off a
URL may stay exposed. Nothing
else is left out: a token that a build script
prints on its own stands in both. Of a step that wrote more than 16 MiB to
one stream the `reason` names the command, the stream and that bound, and
neither place holds the step's own words. After
fixing the cause, restart the publisher to retry
the same head: the process alone remembers that it refused it. A later head
gets its own attempt when `verified`
advances. Under `--locked` a head whose manifests ask for more
than its tracked `Cargo.lock` holds is such a build: Cargo exits 101 and
leaves the lock file as it is, so the checkout stays clean for the next
head. A `campaign sim archive` that exits 4 (a host fault)
or 5 (interrupted), a build step ended by a signal, one that outlives its
wait, and a failed `git` or store call are tried again at the next
interval. A checkout that a kill cut off
part way reads as dirty, and a Git that SIGKILL or a power cut ended can
leave its lock, `.git/index.lock`, in the checkout as well. Git then
refuses every checkout, the recovery below among them: a pass that comes
to its checkout reads
`failed`, and its `reason` names the file. Where the killed Git also left a
changed file, the pass refuses the head as dirty ahead of that, and the
record names no lock. The recovery throws
away each change of a tracked file, so look at what stands there first. With
the unit stopped and no Git running in the checkout, run as `sim`
`git --no-optional-locks -C /data/sim-publish/checkout status --porcelain`.
A half-done checkout of the publisher leaves files of the head that it was
taking. Of any other line copy the file, or the output of `git diff HEAD` for
it, to a place outside the checkout, and find out whose it is. Only then
remove `.git/index.lock`, if it stands and no Git holds it, and recover
the checkout as `sim` with
`git -C /data/sim-publish/checkout checkout --force --detach refs/remotes/origin/verified`.
Where that command succeeded, check that
`git -C /data/sim-publish/checkout status --porcelain` succeeds and prints
nothing. Starting the unit
again also tries a head that it had refused.

The publisher refuses a fetch that moves its tracking ref backwards.
The existing `current.json` can still name a mistaken build. On a
non-fast-forward rejection, stop `sim-host-publish.service`. Each
runner reads `current.json` even if its assignment stays the same.
On each runner host run `systemctl stop sim-host.service` and wait
for the current runs to end. Keep new runners stopped too.
Ask the build lead to reconcile the branch and its
publication log. Keep the service stopped until the operator checks the
corrected tip's full record and confirms the remote still names it.
As `sim` in `/data/sim-publish/checkout`, set `CHECKED` to that commit
and `OLD` to the rejected local tip. Fetch the checked object by its
full ID. Only after that succeeds, restore the local tracking ref.

```sh
git fetch --no-tags origin "$CHECKED" &&
  git update-ref refs/remotes/origin/verified "$CHECKED" "$OLD"
```

If either command fails or the old tip differs, stop and reconcile
again. After a successful update, restart only the publisher. Read
the bucket's `publisher.json` for a pass after that restart. Its
`outcome` must be `published` or `current`. Its `head` must be the
checked commit or a successor whose full record the build lead has
checked. Confirm that `commit` in the bucket's `current.json` matches
that head before you run `systemctl start sim-host.service` on each
runner you stopped. Leave runners that were already stopped alone.

A restarted runner first resumes its stored copy. It can sweep the old
build for another stint. For each runner, wait for a fresh
`hosts/<instance-id>/health.json` written after the restart. Check that
its `build` matches the `build` in the checked `current.json` before you
count that runner as recovered. Keep results from the old build separate.

### Prepare the watch host

The watch runs on its own host of the pinned image, with a role that
lists and reads the bucket and writes only `reports/` and `events/`. It
parses data that the hosts wrote, so it runs on its own host with its own
role, apart from the publisher and every sweeping host. One state
directory serves one bucket.

1. As root, create the user as step 1 of [Prepare a host](#prepare-a-host)
   does, the watch's state directory and a checkout directory that `sim`
   owns:

   ```sh
   useradd --system --create-home sim
   install -d -o sim -g sim -m 0700 /data/sim-watch
   install -d -o sim -g sim -m 0700 /data/sim-host-src
   ```

2. As `sim`, with the pinned Rust toolchain on its `PATH`, check out the
   pinned revision into `/data/sim-host-src`, then build and install
   `sim-host` with the commands of step 2 of
   [Prepare a host](#prepare-a-host).

3. Enable the wait unit of the image's time service, such as
   `chrony-wait.service` or `systemd-time-wait-sync.service`, so
   `time-sync.target` waits for a synchronized clock; the watch's unit
   orders itself after that target, because the watch names events by the
   clock. A wait unit that gives up after its own limit, as
   `chrony-wait.service` does, still releases the target, and the watch
   then starts on the clock the host has. For a hard gate, add a drop-in to
   `sim-host-watch.service` with `Requires=` and `After=` on the wait unit.
   The ordering covers the unit's start only.
   Install `/data/sim-host-src/crates/sim-host/sim-host-watch.service` with
   the bucket's name in place of `SIM_BUCKET`, run
   `systemctl daemon-reload`, and enable and start it with
   `systemctl enable --now sim-host-watch.service`.

The platform owner points a bucket notification for object creation
under `events/` at a topic with its recipients. `sim-host` stores the
events, and the bucket notification delivers them at least once, so a
message can repeat. The bucket keeps every `events/failure-*` object: a
rule that expires or deletes one makes the next watch start record and
announce that identity again.

### Replace `sim-host` on a host

Build the new binary from the pinned revision. Compare the installed
unit with that revision's `crates/sim-host/sim-host.service` and carry
the host's own values, such as `--confirm-slots`, `--system-cores`,
`--disk-reserve` and `TimeoutStopSec=`, into the new unit; its
`ExecStart` names the flags the binary takes. Run `check` with those
values, then:

```sh
install -m 0755 /data/sim-host-src/target/release/sim-host /usr/local/bin/sim-host.new
systemctl stop sim-host.service
mv /usr/local/bin/sim-host.new /usr/local/bin/sim-host
systemctl daemon-reload
systemctl start sim-host.service
```

Replace the publisher's binary the same way with
`sim-host-publish.service`, and the watch's with `sim-host-watch.service`.
Then read back that a record was stored since the publisher started. Its
first pass starts with the unit and puts the record as it starts. On the
publisher, print the second the unit started:

```sh
date -d "$(systemctl show -p ActiveEnterTimestamp --value sim-host-publish.service)" +%s
```

With the operator's credentials, or those of a role that runs `report`,
download the record to a new file and read it only where the download
succeeded:

```sh
RECORD=$(mktemp) && aws s3api get-object --bucket "$BUCKET" --key publisher.json "$RECORD" > /dev/null && jq .written "$RECORD"
```

A `written` later than the start second shows a record built since the
start, under a clock that did not step. It is a freshness read and names
no process: a put the earlier publisher sent can still land behind it.
An equal or an earlier `written` settles nothing: read the unit's log,
and read the key again after `--interval` plus 120 seconds. A denied
read says nothing of the bucket, and a missing object says that no
record stood at the read.
Before you start a publisher's binary that stores `publisher.json`, or
run a `report` that reads it and `reports/latest.json`, make the grants
[Access](#access) names for them: `s3:PutObject` on `publisher.json`
for the publisher's role, and `s3:GetObject` on both keys for each role
that runs `report`.
The watch keeps its state directory across the replacement. A cache entry
written under other read rules carries another format and reads as a
miss, so the new watch reads each such root from the bucket once. On a
state filesystem without the free space [the cache](#the-cache) requires
for a new entry, the watch removes the old entry and reads the root on
every cycle until the space admits its entry.

Before merging a build that adds a report verdict to `main`, verify that
`sim-host-watch.service` is running the updated reader and that every
standalone report site has installed it. If either check is incomplete, run
`systemctl stop sim-host-publish.service` on the publisher before the merge.
Restart publication only after both checks pass. The publisher can
promote the build on the first pass that fetches its commit from
`verified`. That branch can lag `main`. The [report](#report) section
explains how each reader reports the root and the host.

Stopping `sim-host.service` waits for the sweep to end its current runs. The new runner
resumes the same root when the instance id, the state directory and
`--confirm-slots` are unchanged; another slot count opens a new root.
A root recorded with more confirm slots than the runner has gets no
`confirm` until the runner has as many again, as
[confirmation](#confirmation) describes. Before you start the unit with
fewer slots, after `systemctl stop` returns, check every root in
`state.json` whose `confirm_slots` exceeds the new count, the former
current root included: its `confirmation` is `{"state":"idle"}`, its
`pending` is `false`, and `roots/<campaign>/confirm/confirmed` counts
every complete line of its `suspects.jsonl`, where an absent count is 0.
`sim-host status` does not show this for earlier roots. When a root fails
the check, start the unit with the old slot count, let confirmation run,
and check again after the next stop; each start sweeps again and can add
lines.

## The service unit

`crates/sim-host/sim-host.service` runs `sim-host run` as `sim` and
restarts it whenever it exits. `Delegate=cpu memory pids` hands the unit's
cgroup to the runner. The unit sets no `CPUQuota=` or `MemoryMax=`, and
`TasksMax=infinity` lifts the default process cap. `check` reads `cpu.max`
and `memory.max`; `campaign sweep` itself refuses an ancestor `pids.max`
below its workers' process total. `KillMode=mixed` sends the stop signal
to the runner alone. The runner passes it to `campaign`, whose sweep stops
after each worker's current run. The runner kills its own `aws`, `tar` and
report helpers, and after the sweep exits it spends at most 120 seconds
storing the last stint's snapshot, plus up to 5 seconds for the output
of a helper that exited just before that deadline. `TimeoutStopSec=900` covers an assignment `wall` of 600 seconds
plus the sweep's exit waits, flush and archive check, the runner's
observation of the stopped root of at most 60 seconds and that upload;
raise it with the unit before you assign a larger `wall`.
`LimitNOFILE=65536` exceeds the five descriptors the sweep holds per
worker.

A command line that `sim-host` refuses, the unit's `ExecStart` among
them, prints its cause as `sim-host: ` with the cause and, behind it,
`sim-host --help prints the commands and their options`, on standard
error, and exits 64. The unit restarts such a start every 30 seconds,
so its journal holds the cause and that line for each attempt.
`sim-host --help`, or `-h`, as the only word prints the usage on
standard output and exits 0. A flag's value of no bytes is refused:
`--state "$STATE"` with the variable unset reads no directory. A word
that is one of the command's own flags is no value either, so the flag
ahead of it is named as lacking its value; a relative path of such a
name is passed behind `./`, as `--state ./--bucket`.

At start the runner moves itself into `runner/` under the unit's cgroup,
enables the `cpu`, `memory` and `pids` controllers for that cgroup's
children and for the children of `confirm/`, and passes the sibling
`campaign/` to `campaign sweep` as `--cgroup-root`. The sweep runs in
`campaign/sweep/`. Each root's `campaign confirm` gets its own cgroup
root, `confirm/<nonce>/`, named by the root's nonce, so a group that one
root's confirmation leaves behind never holds another root's.

## Measured partition

The first hosts of the host set, On-Demand `c7i.8xlarge` instances (32
vCPUs, 64 GiB) of one AL2023 image, measured these values, and the unit
and the assignment below use them:

- With 29 workers, the host's busy CPU less the sweep group's CPU over
  60 seconds was 0.13 CPU: the system, the runner and its store calls.
- With 29 workers, one worker's cgroup peaked at 210 MiB of memory and
  the sweep group at 3.9 GB. The assignment's `memory` is 1 GiB per
  worker, about five times that peak.
- A state directory with two builds and their roots held 350 MB of a
  200 GiB root volume. The unit sets `--disk-reserve` to 16 GiB.
- `--confirm-slots 1 --system-cores 0` gives 30 workers. With them the
  stint share of [Health and `status`](#health-and-status) measured 0.933
  on each of five hosts. The workers' one-CPU quotas sum to 30 / 32 =
  0.9375 of the host; the share also counts the sweep controller, which
  has no quota.
- The assignment's `stint` is 600 seconds. With 600-second stints a new
  build reached every host 15 to 19 minutes after it was published.

```json
{"format":1,"name":"sim","profiles":["cluster-swarm","cluster-swarm","cluster-pressure","upload","contended"],"counts":{},"batch":30,"wall":600,"memory":1073741824,"processes":64,"stint":600}
```

`contended` runs the `faulted` upload plan with the storage's chaos points
armed, so the hosts sweep the rare outcomes those points return: a busy
gate or capture mutex, and a credit reservation whose exchanges are counted
as lost. The hosts sweep it once the operator stores the changed
`assignment.json` in the
hosts' bucket with the operator's credentials; each host reads it at the
start of its next stint and sweeps it from the stint after its
[profile probe](#the-profile-probe), and a change of `profiles` alone
keeps each host's root. The build that `current.json` names lists
`contended`, as every build of `main` since the profile was added does;
the probe of a build whose launcher takes `--profile` refuses a copy
whose build lacks a profile of the assignment, and each host keeps
sweeping its previous copy.

With `wall` equal to `stint`, a run that starts just before the `--for`
time can keep the sweep open for about one more stint length, as step 7
of [a stint](#a-stint) describes. Over that tail only the runs still
going add CPU while the capacity grows with the elapsed time, so the
stint's share can fall below 0.9.

Measure again on another instance type.

One run of each recovery profile at `restarts=20` takes every cut of its table,
and a further root repeats it. Sweep them for one stint of a new build, and not
on hosts of their own: the hand sweep of
[Recovery crash windows](../../crates/campaign-supervisor/README.md#recovery-crash-windows)
takes that stint on one host.

A second example assignment sweeps the three recovery profiles,
`recovery-16k`, `recovery-512` and `recovery-torn`, at `restarts=20`,
which lets a run of each take every cut of its built-in table, as
[Recovery crash windows](../../crates/campaign-supervisor/README.md#recovery-crash-windows)
describes:

```json
{"format":1,"name":"sim-recovery","profiles":["recovery-16k","recovery-512","recovery-torn"],"counts":{"restarts":20},"batch":30,"wall":600,"memory":1073741824,"processes":64,"stint":600}
```

One assignment holds one `counts` object, which every sweep of its roots
takes, and a bucket holds one `assignment.json`. So the first example's
hosts keep the default counts, and the recovery profiles sweep from a
bucket of their own, with its own hosts, publisher and watch host, each
prepared as [Prepare a host](#prepare-a-host),
[Prepare the publisher](#prepare-the-publisher) and
[Prepare the watch host](#prepare-the-watch-host) describe with that
bucket's name and grants.

The recovery assignment's `memory`, `processes`, `batch`, `wall` and
`stint` are the first example's. The list above chose `memory` from one
worker's measured peak and measured the build spread at that `stint`,
both for the first example's profiles. Before the operator stores the
recovery assignment, measure a recovery worker's peak on one host of the
type: run the hand sweep that
[Recovery crash windows](../../crates/campaign-supervisor/README.md#recovery-crash-windows)
gives, at `--set restarts=20`, with the unit's worker count and
`--memory 1073741824` in place of the sweep's 2 GiB default, and read
`memory.peak` of each worker's cgroup under the sweep's cgroup root
before the sweep ends. The first example's `memory` is about five times
its measured peak; set the recovery document's `memory` from its own
peak the same way. A suspect of class `out of memory` or a missing peak
is no measurement of headroom. A raise of `memory` after the store needs
`check` again, as step 4 of [Prepare a host](#prepare-a-host) says.

The count of 20 is ruled as it reads, by the workstream's lead on the
owner's delegation of 25 November 2026 (OQ-2.1 of `chaos/interview.md`,
"Ruled for the owner"), and the assignment runs at that count. To put
this assignment in force, the operator stores that
document, with the operator's credentials, as the `assignment.json` of
the bucket whose hosts sweep the recovery profiles, as step 3 of
[Prepare a host](#prepare-a-host) describes.

In a root at `restarts=20` or more, `campaign sweep` also exits 1 for
`no_window`: each profile with 64 runs or more lists its stored planned
crash windows with a zero or folded total, and a profile with an empty
`windows` map stays off it, its coverage unknown, as
[Recovery crash windows](../../crates/campaign-supervisor/README.md#recovery-crash-windows)
describes. That exit sets `alarm` in the host record as it does for
`unreached`. `report` flags the root `no_window`, with each listed
profile's windows in the flag's detail, and exits 2 for it whatever the
host's state, as [`report`](#report) describes. `watch` counts that flag
in its daily summary, and its `alarm` alert opens for a
running host, whose reasons name the alarm, as [Host events](#host-events)
describes. The entries stand under `sweep_status.no_window` of the root's
`status.json`. Classify each entry as `docs/agents/simulation.md`
describes.

## The assignment

`assignment.json` in the bucket is one JSON object, at most 1 MiB. When
it starts and at the start of every stint the runner reads it and
`current.json`, waiting at most 15 seconds, and builds the copy the stint
runs from: the document with the commit record of the build to sweep.
That build is the one [the profile probe](#the-profile-probe) names:
while the build `current.json` names is not usable, the latest document
pairs with the last fetched build or with the build of the copy in
force, so a copy can hold a new document beside an older build. It
stores the copy at `assignments/<sha256>.json` in its state directory and
records that SHA-256 in `state.json` after the copy is synced, then
removes every other copy. A copy whose encoding would pass 1,052,672
bytes (1 MiB plus 4 KiB), or that cannot be stored, is refused and the
previous copy stays in force. A copy also waits for the
[profile probe](#the-profile-probe) of its build, profiles and counts, and
a copy
the probe refuses leaves the previous copy in force. A read that fails
or does not parse changes neither the copy in force nor the last
documents that parsed, which still take force once their build is
fetched and their pair admitted, and
the health record names the error under `assignment_error` until a read
parses. A read still running after the 15 seconds goes on beside the
stint, and when it then fails, its error reaches the health file with the
next write of the record, up to 60 seconds later while the runner's poll
runs. A copy that
is missing or differs from its digest is written again from the next
read whose pair has a verdict that admits it. A refusal, and a stored copy that did not load at start, stay named
under `assignment_error` until the runner accepts a copy, in the
`stopped` record too, whatever the reads in between return; beside a
read's error the record names the two joined by `; `, the copy's first.
The waits the runner sets on its roots after a restart take the stint
length of the copy in force once the read at start is composed. With no
copy in force they take the stint of that read's document, and 60
seconds when no document was read either.

| Field | Meaning |
| --- | --- |
| `format` | 1 |
| `name` | 1 to 64 letters, digits, `-` or `_`; the first part of each root's campaign name |
| `profiles` | at least one profile, swept in order; each 1 to 242 bytes of printable ASCII other than space, `,` and `/`, and neither `.` nor `..`; a profile listed twice gets twice the batches; joined by commas, the profiles hold at most 131071 bytes, the longest argument a host passes to `campaign` |
| `counts` | the `--set KEY=COUNT` values of every sweep, an object of whole numbers whose keys are printable ASCII other than space and `=`, and other than `root`; each `KEY=COUNT` holds at most 131071 bytes; may be empty or absent. The joined profiles and the counts' `--set KEY=COUNT` arguments take at most 1048576 bytes of `execve` space together, counting each argument's bytes, its NUL and an 8-byte pointer |
| `batch` | seconds per worker batch (`--batch`), 1 to 4294967295 |
| `wall` | seconds one run may take (`--wall`), 1 to 4294967295 |
| `memory` | bytes of memory per worker (`--memory`), at least 1 |
| `processes` | processes per worker (`--processes`), 1 to 4194304 |
| `stint` | seconds per stint (`--for`), and the wait after a failure, 1 to 4294967295 |

Any other field makes the document unreadable. A member whose value is of
another type than its row states is refused by its name, as
`the assignment's memory: invalid type: string "1GiB", expected u64`. A
member given twice keeps the reader's own line, which names a
`duplicate field` or gives the line and column of an earlier value of
another type; where its last value is of another type, that value is
refused by the member's name. The build comes from
`current.json`. The whole copy takes force together, once the pair of
its build and what the probe asks of it, its profiles and its counts,
has a verdict that admits it. With the build, the set of `profiles` and
the `counts` of the copy in force, that verdict stands, so
a change to any other field applies to the next stint. A change to the
set of `profiles` or to `counts`, or a new build, applies to the first
stint that starts after its probe admits the pair; while the pair is
refused or
has no verdict, the previous copy stays in force with every field. Of
an accepted copy, a change to the build, `name` or `counts` opens a new
root, because a root binds one build, one campaign and one set of
counts; any other change stays with the same root.

### The profile probe

A sweep freezes a profile only when the archive's worker lists it with
its held bounds, implemented and unqualified; a family member's name has
no profile line of its own and is refused. The runner asks the build that
question before a copy comes into force. A build whose launcher takes
`--profile` refuses, once and by name, a document that names a profile
the build cannot sweep, and the host opens no root for that copy. A build
whose launcher predates the flag answers the same probe with its usage
text and exit 2: its copy comes into
force unprobed, and a sweep that meets such a profile exits 2 before any worker
starts, which counts as a failed stint.

A sweep also holds its `counts` against the listing before its first run:
against each profile, each control it schedules beside one and each
history it schedules. So a mistyped count, or one below what a new
build's history needs, would end every sweep of every host that takes
the document, until a person stores another one or a build that takes the
count is handed out. The probe of a document with `counts` therefore asks
the build what its listing would refuse a fresh sweep of these profiles,
with their scheduled controls and histories. The refusal is a reason of the
listing's own checks, which names the count where the rule is one count's, as
`unlisted count restart` or
`history h6-get: actors lies outside 13..=18446744073709551615`, and names
none where the recorder's rule fails, as `recorder counts cannot hold
the manifest`. Of several faults the sweep can name another one first. The
recorder's rule counts the digits of a run's root, which
differ from one campaign to the next. The probe asks for the roots 1 and
18446744073709551615, the least and the greatest that a campaign can draw,
so it can refuse counts within one chunk of the limit that one root would
have passed. The refusal names no count. `records`, and `bytes` divided by
48, both have to hold the manifest: raise each of the two that is short, within
the listing's own bounds; where neither is, the refusal has another cause. Each
of the two needs at least `c + c/every + ring + 5`, where `c` is the count of
43-byte pieces of the manifest without its `cpu` line and `c/every` is rounded
down, and at least `ring + 6`, or `ring + 7` where `every` is 1. The other
causes are a `c` past 65536 and a `pending` that, times 48, passes 64 bits. A
listing whose roots leave out one of these two
is refused as `root fails its listed form`, since some campaign's root
would be. A sweep can still end for what no listing
holds, as its cgroup, its root directory or the progress stored there.

A build of an earlier commit can lack one flag or both. What the probe asks
of the profiles and the counts, and which of the two nobody judges then:

| Document and launcher | First question | Last question | Profiles or counts unjudged |
| --- | --- | --- | --- |
| no `counts`; takes `--profile` | the profiles | the same | none |
| `counts`; takes both flags | the profiles and the counts | the same | none |
| `counts`; takes `--profile` alone | both, answered with the usage text | the profiles | the counts: a count it cannot sweep ends the sweep, as a failed stint, and `assignment_error` says nothing of it |
| takes neither | answered with the usage text | answered with the usage text | the profiles, with the note below, and the counts, with none |

A verdict belongs to a pair: the build and the document's profiles,
sorted and distinct, with its counts. The build is the one the runner
would sweep the
latest documents with: the build `current.json` names when it is on disk
and no fetch of it runs, else the last fetched build under the same
condition, else the build of the copy in force under the same condition.
With no such build the copy in force stays as it is, and a probe that
returns is dropped. When that pair has no
verdict, the runner
probes it on its own thread, one probe at a time: it checks the build
against `builds/<build>/record.json` and runs

```sh
builds/<build>/campaign sim capabilities --archive builds/<build>/archive \
  --artifacts <state>/probe --profile <names> [--set KEY=COUNT]...
```

with the names joined by commas and one `--set` for each count, waits at
most 600 seconds on the
monotonic clock for each command, and tries to remove `probe/` when the
command ends. A new pair waits for a running probe to end. The probe of a
document without `counts` judges the profiles alone. The sweep's other
refusals then still end the
sweep itself: another manifest version or other recorder constraints, a
cluster line without its generator or minima, a control that the archive
does not list or
that declares no failure, or, under a listing below
version 4, a history that expects no pass: such a listing declares no
failure for it. A listing of version 4 or later holds a `fails` line
for each history that expects no pass. One that lacks the line does not
parse: the launcher names `the capability listing is refused` and exits
with a code other than 0 and 2, and the probe gives no verdict.

| Probe | What follows |
| --- | --- |
| exit 0 | the pair is admitted |
| exit 2 with a line that opens with `usage: campaign sim` on standard error and nothing on standard output, to the last question | the build's launcher predates `--profile`: the copy comes into force as it did before the probe existed, and `assignment_error` reads `the build's launcher takes no --profile; its profiles went unprobed` while that copy is in force, until a later copy's refusal or failed probe replaces the note or the runner restarts |
| any other exit 2 with one reason | the pair is refused: the previous copy stays in force, and `assignment_error` reads `the profile probe of builds/<build> refused the copy: ` and the launcher's reason, which is the `reason` of its JSON line on standard output, also where other lines stand beside it, or the last line of its standard error when standard output is blank. The reason names the first profile the rule refuses, or is one of the listing's checks at these counts; a launcher that refuses the archive itself also exits 2, with that reason. The runner asks again for that pair after the same wait as behind no verdict |
| exit 2 with text on standard output and no one reason in it, any other code, a signal, a command that does not start or that outlives its wait, or a build that fails its check | no verdict: the previous copy stays in force, `assignment_error` reads `the profile probe of builds/<build> gave no verdict: ` and the cause, and the runner probes that pair again after the stint length in force, 60 seconds with no copy in force. A document that names another pair is probed without that wait, and the runner remembers the wait of the last refused or failed pair alone |

A verdict takes effect when the runner next builds the copy, which it
does at its start and at the start of each stint. A document that names a
new set of profiles or other counts therefore waits for its probe and for
the next stint
after it, and takes force there only where it is still the wanted one: a
document that the runner's latest read has replaced by then is passed over.
A fetched build is
probed when its fetch returns. While a
probe runs, the previous copy stays in force and `assignment_error` reads
as before. With no copy in force, as at a first start, the runner stays
in phase `blocked` and starts its stint when the verdict arrives. A
refused pair keeps its refusal and is probed again after the stint length in
force, 60 seconds with no copy in force. The launcher exits 2 also for a fault
of the host, as where the host names a system preload or the loader's listing
fails, and nothing in the answer tells the two apart. So behind a repair of the
host the next probe admits the pair, and the runner needs no restart.
When a stint composes, whether or not it finds a usable build, the
runner keeps the verdict of the pair it would
put in force and of the pair in force and drops every other, and a copy
that takes force drops the verdict of the pair that left force. A pair
whose verdict was dropped is probed again when the documents name it
again. A pair that the documents leave and name again between two
stints keeps its verdict, since it is the pair the next stint would put
in force. A
fetch that returns for a build, with or without an error, drops that
build's verdicts and its retry wait, since it
may have replaced the tree they judged, and it marks a probe of that
build that still runs, whose result is then dropped. This holds also
for a fetch that wrote `record.json` alone and left the tree as it was:
the pair in force is then probed once more, and a change of another
field of the document waits for that verdict. A restart forgets
every verdict. After a restart the pair of the copy
that `state.json` names counts as admitted without a probe while its
build is on disk as that copy's commit records it. A probe that
returns after the runner's pair changed, to another build, another
set of profiles or other counts, is dropped, whatever it says, with one
exception: a
refusal of the fetched build under the latest document is
kept where that build stopped being the runner's choice because it
fails its check, so that the next stint
[forgets the build](#fetching-a-build).

The unprobed note and a probe's refusal or failure are assignment
errors. Each adds a warning, so [`status`](#health-and-status) exits 1
while the record names one, unless the record also holds a condition of
exit 2, which takes precedence.

### Fetching a build

A build that `current.json` names and that is not on disk is fetched on
its own thread beside the sweep, one at a time:

1. `head-object` gives the length and ETag of `archive.tar` and
   `campaign`. The fetch refuses an archive past 5,000,000,000 bytes, the
   largest body of one put, a binary past 4 GiB, and a download when the state directory's free space less
   `--disk-reserve` holds less than twice the archive plus the binary:
   the tar stays on disk until its members are unpacked.
2. Both objects go to `builds/.fetch-<build>/` with `--if-match` on that
   ETag, checked against their stored checksums and their header
   lengths, so an object replaced after its header was read is refused.
3. The runner reads the tar's headers before it unpacks. The first must
   be a ustar header, so a compressed file is refused. Every header must
   hold its own checksum and a plain octal size, and be a regular file, a
   directory with no data, or a GNU long name of at most 4096 bytes. A
   pax header, a link, and a regular file whose name ends in `/` are
   refused. The entries are the regular-file members and the
   directories, including each directory on the path to a member that
   has no header of its own, at most 100000 in all, with at most 8 MiB
   of directory paths. Free space less the
   reserve must hold each file rounded up to 4 KiB plus one 4 KiB block
   for each entry, with an inode each and 64 more.
   `tar --no-same-owner -xf` then unpacks the archive into a directory
   of its own, which must hold only the directory `archive`, made of
   directories and regular files, at most 100000 entries and 16 levels
   deep.
4. The build record's SHA-256 must be `<build>` and the binary's SHA-256
   the commit record's `campaign`. The binary's
   `campaign sim capabilities` must accept the archive within 600
   seconds.
5. The tree is synced, file by file and then directory by directory, and
   renamed to `builds/<build>/`, replacing a directory there that failed
   the check.

Any failed step removes the staging directory, giving its directories
owner access first when a read-only one blocks the removal, and names the
cause under `fetch_error`. A fetch that downloads holds `builds/` to
the private-directory check of the state directory ahead of its first
store call and of every removal under `builds/`, and names a refusal
by that path, a link in its
place included. A step that fails before the replacement
leaves an existing `builds/<build>/` as it was. The replacement removes
the old `builds/<build>/` before its rename, so a failed rename leaves no
build there, and a failed sync after the rename removes the new
`builds/<build>/`; either way the next fetch publishes it again; the
host keeps sweeping the build it has, and the fetch is tried again after
one stint length of the latest document read. The wait holds for the commit whose fetch failed: a
commit that `current.json` names in its place by then is fetched with no
wait. A fetched build is [probed](#the-profile-probe) when
its fetch returns and adopted at the next stint that starts after the
probe admits it. It stays the runner's choice while `current.json` names
a build that is not on disk; a newer build that is on disk, or whose
fetch returns first, takes its place. The runner forgets the fetched
build at the stint in which `current.json` names another build id and
either that build is usable, so the stint selects it, or the fetched
build's pair is refused, whichever build the stint selects and whether
or not the fetched build's `record.json` still reads. A refusal counts
also where it returned after that record stopped reading, ahead of the
stint that forgets the build; one that returns behind that stint finds
the build forgotten and is dropped. A fetched
build that fails its check while no fetch of its id runs is forgotten in
that stint as well, since no probe can ask a build that fails its check.
Where the runner still holds a refusal of it under an earlier set of
profiles, that refusal is its last verdict, and the stint names it.
With no refusal held, the stint goes on as if the build had not been
fetched. The check also fails on a read error that would pass later;
the fetch of the build `current.json` names goes on either way. A
fetched build that reads is asked under the new
set and stays, and so does one whose id a running fetch names: the
runner judges no tree that a fetch may be replacing. A stint that
forgets a refused build names the refusal under `assignment_error` and
builds no new copy, unless it selects the build `current.json` names;
the stint after it judges the pair of the build it selects. The next store
pass removes a forgotten build's directory under the rule of
[Snapshots and root deletion](#snapshots-and-root-deletion). A
`current.json` that names the fetched build's id under another binary
digest names no other build: the installed binary stays the runner's
choice, and its refused pair stays named, while no fetch of that build
id runs. While the fetch of the named binary runs, the build is not
usable, so a stint then selects the build in force and judges its pair,
unless the build in force has that id too; then the stint is `blocked`.
That wait ends when the fetch returns, when a probe returns a verdict,
or after one stint length. The stint that follows reads the documents
again, and where they then name another build that is on disk, it
selects that build and sweeps it once its pair is admitted, while the
fetch of the first id still runs.
A fetch that finds a tree at `builds/<build>/` replaces it, so it starts
only while nothing the runner started runs from that tree: the sweep of
the copy in force, a `confirm` of a root of that build, the build's
profile probe, and a store pass that was given a root of that build
when it started. While one of them runs, the fetch waits, and from then
on the runner starts no further `confirm` or probe on that build, and a
store pass that starts leaves out the roots of that build alone, so the
ones that run only end; the sweeps of the copy in force go on, and so do
the snapshots and the deletion of the roots of every other build. A
root that a pass left out keeps the error that `upload_error` named for
it. The wait
counts the readers that this runner process started. The unit's
`KillMode=mixed` ends every process of the unit before the runner
starts again, so none outlives it there; behind a runner that was
killed outside the unit, wait for its children to end before you start
the next one.
While it waits, `fetch_error` of the health record reads
`the fetch of builds/<build> waits for ` and the readers that run, of
`the sweep`, `a confirm`, `the profile probe` and `the store pass`,
joined by commas, then ` to end: ` and why the fetch is due: the
build's failed check, or
`builds/<build>/record.json names another campaign binary`, or
`names another commit` where the record differs in its commit id
alone. It stands
beside the error of an earlier failed fetch, the two joined by `; `,
and is a warning of [`status`](#health-and-status). The fetch starts at
the first poll at which none of them runs, which is a stint boundary
where the copy in force names that build. A read of the documents that
names a build on disk ends the wait, and so does a stop of the runner:
the `stopped` record names no wait, and the tree stays as it was. While
the fetch runs, a store pass leaves out the roots of that build in the
same way.
`sim-host retire` is another process and takes no part in the wait;
[Clear a failing build's roots](#clear-a-failing-builds-roots-from-a-host)
says what a replacement costs it.
A fetched build whose probe gives no verdict stays the
runner's choice and is asked again each stint, since a probe without a
verdict says nothing of the build. It leaves when the named build's
fetch returns or the named build becomes usable. Where that fetch is
refused for lack of room, `fetch_error` names the bytes and inodes the
build needs and the free ones, and the fetched build keeps its tree
while it passes its check and the runner runs. A restart of the runner forgets the fetched
build: the next store pass removes its tree, unless a root, the stored
copy or `current.json` names that build, and the room it held is free
for the named build's fetch. A new build in `current.json` reaches a host
within two stints when the download and the probe finish within the stint
that read it.

A build already at `builds/<build>/` is admitted when its build record
and binary have the digests of its own `record.json` and that record
equals the commit record, its commit id included. A build whose record
is missing, damaged or under another commit id
while its build record and binary still have the commit record's digests
gets a new `record.json` and no download, so the archive a running sweep
or `confirm` uses stays in place. Where that file cannot be replaced,
the build is fetched again, and the error of a download that then
fails ends with `; the record alone was not replaced: ` and the cause.
Any other build without a valid record
is fetched again. The sweep's archive verification checks the other members before
each use. Before each sweep, each `confirm` and each snapshot the runner
checks the binary against `builds/<build>/record.json`; a binary whose
length, inode and change times are unchanged is not read again. A file
whose length or times change between its open and the end of its read
gives no digest: the check fails with
`<path> changed while it was read`, and the next check of a file that
stands still passes. The read ends at the length the file had at its
open. A change that keeps the length inside one tick of the
filesystem's clock can go unseen.

The same check holds `builds/<build>/` and `builds/<build>/archive/`
to the private-directory check of the state directory, each where it
stands and ahead of every read of a file under it: a directory that
another user can write, or a link in its place, is refused by its path,
and a fetch of the build `current.json` names then replaces the entry
itself and never writes through it. The refusal reads
`chmod 00700 cures this user's directory, another entry gives way to one: `,
the path and the cause,
and a runner whose build in force fails this check names it as the
reason of phase `blocked`. `status` and
[`report`](#report) quote 256 bytes of a reason, and the cure stands
at the front of the line, so those bytes hold it also behind the words
of a fetch's wait or the root's name of an upload error, where that
reason stands first in its field. The check refuses
one of the two directories whose mode gives its owner no search
permission in the same way, with the cure ahead of
`<path> has mode <mode>, which gives its owner no search permission`. For a build that `current.json` does
not name, a person does what the line says: `chmod 00700` on a directory
of the runner's user, and in place of a link or of another user's
directory a directory that the runner's user made, with the build's
files in it. GNU `chmod` clears the set-user-ID and set-group-ID bits
of a directory for a mode of five digits and keeps them for `700`. A directory takes a `chmod` in place, unlike a file: an
entry is made in it only by a call that its mode admits at that time,
and the three files keep their own check. For the build that a stint
sweeps or a fetch would reuse, `builds/<build>/archive/` also has mode
0700, the mode a fetch leaves and the one `campaign` takes an archive
directory with. Any other mode reads as a build that is not on disk,
with the same cure ahead of
`<path> has mode <mode>, and campaign takes an archive directory of mode 700 alone`:
the fetch of the build `current.json` names replaces the tree, and a
fetch gives such a tree no `record.json` alone. A stored archive whose
directory unpacks to another mode fails its fetch with that line and
no cure. For that build the
binary's mode also gives its owner execute permission, as a fetch
leaves it. A binary without it reads as a build that is not on disk in
the same way, with
`<path> has mode <mode>, which gives its owner no execute permission`.
`retire`, a `confirm`
and the snapshots of a root hold the archive directory to the
private-directory check alone and to no exact mode: `campaign confirm`
names an archive directory it does not take as its own failure, and a
binary that its owner cannot execute fails their start.
The same check refuses a
`record.json`, an `archive/build` or a
`campaign` that another user can change, for the runner and for
[`retire`](#clear-a-failing-builds-roots-from-a-host) alike: a file that
belongs to another user, or that its group or other users can write. It
opens each file once, checks the opened file and reads it through that
descriptor, and names the path, as in
`<state>/builds/<build>/campaign is writable by its group or other users`.
A fetch gives the three files modes that pass. `tar` gives each member
its archived mode less the process umask, 0664 for a member archived
with 0664 under umask 002, so the fetch takes the group and other write
bits from every directory and file it unpacked; it sets the binary to
0755 before it checks the staged tree and writes `record.json` with
0600. A runner whose build fails the check names the path as the reason
of phase `blocked`. Where `current.json` names that build, the fetch
above replaces the tree, or `record.json` alone when the other two
files pass, and the stint starts again when it returns. The runner
corrects no mode itself: a process that opened the file for writing
keeps that descriptor through a mode change, and a fetched file is a
new one. A build that `current.json` does not name is not fetched: its
roots' `confirm` fails and their snapshots are named under
`upload_error`, with the path, until a person puts a fresh copy in
place: a new file whose content that person has checked, made with a
safe mode from its creation beside the path and renamed over it, as
`install -m 0755 CHECKED PATH.new` followed by `mv -T PATH.new PATH`
does. GNU `install` alone unlinks the old file and writes the new one
under the path itself, with no rename, so a reader can meet a part of
it. A `chmod` in place is not enough, for the reason above.

## A stint

Each stint the runner:

1. Reads the assignment as above, and starts a fetch, the store pass and
   a [profile probe](#the-profile-probe) on their own threads. With no
   assignment in force, it records phase `blocked` and tries again after
   60 seconds. Every `blocked` wait, with or without a copy in force,
   ends early when a fetch returns a build or a probe returns a verdict
   during it, and the next stint builds its copy with them. A fetch
   that fails ends no wait: `fetch_error` names the failure when the
   fetch returns, and the wait runs its length.
2. Checks that `builds/<build>/` holds the assigned build and binary; when
   it does not, it records phase `blocked` and tries again after one
   stint length. The current root stays current. A runner that restarts
   with a stored copy whose build has left the disk waits this way, and
   the fetch and the probe of the build `current.json` names end the
   wait.
3. Resumes the current root when its recorded instance id equals this
   host's, its build, name and counts equal the assignment's, its confirm
   slot count equals `--confirm-slots`, and fewer than three stints in a
   row failed on it. Otherwise it opens a new root named
   `<name>.<instance-id>.<nonce>`, with 16 random bytes drawn once, and
   leaves the old root on disk as it was. A root opened after three
   failures keeps the old root's wait. When `state.json` cannot record a
   new root, the runner keeps the current root, records phase `blocked`
   and tries again after one stint length.
4. Records phase `waiting` while a failed sweep's wait lasts, and phase
   `held` while the root's confirmation is held.
5. Skips the stint and records phase `full` when the roots' filesystem has
   less than `--disk-reserve` bytes free, and phase `blocked` when its
   free space cannot be read, the partition leaves no worker count from
   1 to 1024, or the root has used every stint number.
6. Records phase `blocked` when the workers' `memory`, 2 GiB for each
   confirm slot and its triage slot, and `--system-memory` pass
   `MemTotal`.
7. Runs `campaign sweep --for <stint>` with
   `online CPUs - (confirm slots + 1 + system cores)` workers. After the
   `--for` time the sweep starts no run; each run in progress continues
   until it ends or reaches its `wall` limit, and the sweep then spends
   its exit waits, flush and archive check before it ends. When the
   sweep ends, the runner reads the root's `sweep-status` and suspect list
   length beside the CPU sums, waiting at most 60 seconds, and the next
   pass builds the root's snapshot from that observation, so the stored
   status pairs the work and the CPU sums of the same stint. A current root
   with no such observation, as after a restart, is observed at the top of
   the next stint, before its sweep starts. A check for the root's
   `sweep.json` that fails there is named under `upload_error` by the next
   pass.
8. Runs one `campaign confirm` at a time beside the sweep, as
   [confirmation](#confirmation) describes.
9. Replaces the health record.

| Sweep exit | What follows |
| --- | --- |
| 0 | the next stint, with `alarm` cleared |
| 1 | the next stint, with `alarm` set for the root |
| any other code, a signal, or a sweep that does not start | phase `waiting` for one stint length; after three failed stints in a row, a new root for the same build |
| any exit after SIGTERM or SIGINT reached the runner | the runner stops; the stint counts as no failure |

A failed sweep's wait is kept in `state.json` as a deadline on the boot
clock (`CLOCK_BOOTTIME`) with the kernel's boot id, so wall-clock steps
leave it unchanged. A restart on the same boot waits the remainder, cut to
one stint length; a restart after a reboot waits one full stint length.
The wait clears when the next sweep starts.

SIGTERM and SIGINT go to the running children and halt the store calls in
flight, which then record no error; the runner then stores the snapshots
of its roots, the current root first, within the first 105 of 120
seconds, names each of its roots the time ran out on under
`upload_error`, writes phase `stopped` to its health record, and stores
that record as soon as the snapshots end, within what is left of the same
120 seconds, at least 15 seconds when the local snapshot work stops at its
cutoff. It then exits 0. The 120 seconds count from the start of the
final uploads, after the runner's helper threads end. A stop that the
platform cuts short, or a put of the `stopped` record that fails before
it writes, leaves the last stored record of the running runner; a put
that times out or is cut short leaves either record, because the bucket
may have taken it. A failed put is named under `upload_error` in the
local record. From the stop signal until the `stopped` record lands, the
stored record is the last one stored while the runner ran, and the report
judges its age from its `written`. An error
inside a stint, such as a failed write of `state.json`, halts the store
calls and stops both children first, and the runner exits 1. A runner that
cannot start exits 2: another runner holds the state directory or serves
the instance, or the instance id, `state.json`, the cgroup layout or the
signal handlers fail. After taking the lock, a runner that cannot start
writes a health record with phase `blocked` and the reason.

One runner process at a time serves an instance. `run` takes an
absolute `--state`, the form the unit passes; a relative one is a usage
error, exit 64. It locks `runner.lock` in the
state directory first, so a second runner of the same `--state` exits 2
with `another runner holds <state>`. It then reads the instance id and
binds the abstract Unix socket `sim-host-run.<instance-id>`, which it
holds until it exits. A second runner of the instance under another
`--state` finds the name taken: it prints
`another runner serves instance <instance-id>`, writes that reason to
the `blocked` record of its own state directory and exits 2 before it
loads `state.json` or makes a store call. A metadata
read that fails refuses the start under the state directory's lock
alone. The unit names no network namespace, so every runner of a host
shares the socket's name; a runner in another network namespace does
not. The socket is close-on-exec, and the kernel frees the name when the
runner exits, a kill included, so the lock has no file to clean up and no
clock. Where `SIM_HOST_METADATA` is set, the name is
`sim-host-run.<instance-id>.<address>`, with the socket address that
gave the id: the peer address of the connection that answered the id
request, as the kernel reports it. Both metadata requests connect to the
first address the variable's text resolves to, in the one lookup of the
start. So the lock belongs to the id that address gave: two texts that
the kernel connects to one service address, as `127.1:<port>`,
`127.0.0.1:<port>` and `0.0.0.0:<port>` for a service on the loopback
address, name one lock, an IPv4-mapped address names the lock of its
IPv4 form, and a peer at the default address names the lock of an unset
variable. A text that
resolves to no address refuses the start at the id read. A host name
whose first answer differs between two starts names two locks. A host
leaves the variable unset, and two runners whose requests reach
different service addresses do not exclude each other.

The lock orders runner processes and nothing else. A put that a killed
runner had already sent can still reach the bucket after its successor
stored a record. An abstract name has no owner or mode: any process in
the host's network namespace that binds the name refuses the runner the
same way. A `sim-host`
built before the lock binds no name, so it and a newer runner do not
exclude each other under two state directories. A `sim-host` that names
the lock by the text of `SIM_HOST_METADATA` and one that names it by the
peer's address share a name where the variable is unset, or where its
text is that address's own form, is no IPv4-mapped address and names another
address than the default, as `127.0.0.1:<port>`. Under any other text of
the variable the two builds
name two locks: stop every runner of the instance before a runner of the
other build starts, on an upgrade and on a rollback alike.

## Confirmation

The runner starts `campaign confirm` for a root of this instance when its
`suspects.jsonl` holds more complete lines than `confirm/confirmed`
records, or, unless the current root is held on `backlog`, when an
earlier `confirm` admitted jobs and ended before its dispatch queue was
empty, or when its confirmation is `failed`. `confirm/confirmed` is how
far the list was read and no count of runs that passed, as
[`report`](#report) says of `confirmed`. A list that cannot
be read also starts one, so `campaign` names the fault, and so does a
cursor that reads and holds no count, or more than 64 bytes. A cursor
that the runner refuses or cannot read starts none, as
[Snapshots and root deletion](#snapshots-and-root-deletion) states. A symlink at the
list's path gives no count of unread lines, so that count starts none:
the store pass names it under `upload_error` and keeps the root. A root
whose queued jobs or failed `confirm` call for one over such a link
records `confirmation` `failed` with `<path> is a symbolic link`, or
stays `held` with that reason, and tries again after one stint. Each
poll made
while no `confirm` runs
considers the current root and one earlier root of this instance in
order, and starts a `confirm` for the first that needs one. It counts the
newline-terminated lines in at most 1 MiB of each list it reads. The
current root comes first, unless its confirmation ran last. The earlier
roots are taken in turn, and a root keeps its turn until a poll considers
it: a poll that starts the current root's `confirm` first leaves the
earlier root for the next poll. The turn order is kept in memory and
starts again at the first earlier root when the runner restarts. Each
root is confirmed with its own build, its own slot count and its own
cgroup root. Roots of another instance are left as they are. A root
configured with more confirm slots than the runner has now waits until
the runner has as many again. An earlier root in `backlog` with admitted
jobs still queued is confirmed again after one stint length, also with no
new suspect line.

The runner reads `confirm`'s JSON report from its whole standard output.
It reads a refusal as the backlog hold when the refusal begins
`backlog holds ` and ends `; dispose findings or raise backlog`, the text
`campaign confirm` prints for that hold, and a report as complete when
standard error lacks `omitted refusals:`. An exit 4 whose standard error
log cannot be read is `held`. The dispatch tests of
`campaign-supervisor` check the hold text that `campaign` produces with
the runner's `is_backlog_hold` and search the omission text it produces
for the runner's `OMITTED_REFUSALS`, so a change to either text fails
`cargo test -p campaign-supervisor` until the tests' expected text and the
runner's readers match it. Its confirm tests check that the report names
its dispatch under the runner's `DISPATCH` key with the runner's
`QUEUE_EMPTY`, and that the interrupted dispatch state prints as the
runner's `INTERRUPTED`.

| `confirm` exit | Confirmation | What follows |
| --- | --- | --- |
| 0, with a dispatch other than `interrupted` | `idle` | a dispatch other than `queue_empty` is retried after one stint length |
| 0, with dispatch `interrupted` or no readable report | unchanged | the next `confirm` waits one stint length |
| 4, its standard output reporting only the `backlog` hold | `backlog` | the sweep continues; the next `confirm` waits one stint length and a new suspect line |
| 4 for any other reason | `held` | no stint starts on the root until a `confirm`, retried after each stint length, ends as the first or the third row states |
| any other code, a signal, or a `confirm` that does not start | `failed` | the sweep continues; the next `confirm` waits one stint length |

A root whose build fails its check against `builds/<build>/record.json`
gets no `confirm`: the runner records `failed` with that reason and tries
again after one stint length. Each root waits on its own outcome, so a
held old root delays no other root. A held root stays `held` through
later `failed` exits, which say nothing of the hold, until a `confirm`
ends as the first or the third row states; one that ends as the second
leaves it held. The dispatch asks for room
in the backlog behind its probe, its reconciliation and its first look at
the limits, so a report of the `backlog` hold alone has passed those: the
root is then `backlog`, and the sweep
continues as for any full backlog. That report says nothing of what the
dispatch asks behind the backlog: the room under `artifact_bytes` and
`artifact_inodes`, the limits once more, and the start of the attempt. A
hold for one of these leaves the record though its cause can still stand,
and only a later dispatch that reaches the failing check reports it again.
A disposition alone starts no `confirm` of the current root. A `confirm`
the runner signalled
to stop changes no confirmation: its exit and its root are still recorded,
and what it wrote before stands. One that exited before the signal keeps its
outcome. A root with a non-`idle` outcome or queued jobs also waits one
stint length after the runner restarts before its next `confirm`. The
current root held on `backlog` keeps its queued jobs until a new suspect
line starts the next `confirm`.

A `confirm` killed with SIGKILL while its jobs run leaves their cgroups
under `confirm/<nonce>/`, and the next `confirm` of that root holds on
them. A SIGKILL of the runner makes systemd kill the unit's remaining
processes with SIGKILL, `confirm` included. Recovering those attempts
takes `campaign dispatch` on the root's `confirm/state`, run as `sim` by a
process inside the unit's cgroup: the kernel lets a process move between
cgroups only when it may write `cgroup.procs` of their common ancestor. No
procedure for that has been checked on a host yet.

## Snapshots and root deletion

The store pass walks the roots this instance created. For each root with
a `sweep.json` it takes a snapshot: it reads `confirm/confirmed` before
it runs `campaign findings`, so a count that covers every line was
written before the listing was read. It runs `campaign findings` on the
root's `confirm/state` only where that is a directory private to `sim`
and reached through no link, by the check the runner makes on its state
directory; any other is named under `upload_error` and keeps the root.
It reads `confirm/confirmed` under the rule of a build's files: only
where `confirm/` is such a directory and the file belongs to `sim` with
no write access for its group or others, as `campaign confirm` makes
both. Any other cursor is refused by its path, under `upload_error`
and as the root's `error` in a listing of
[`retire`](#clear-a-failing-builds-roots-from-a-host), and the root
stays. The runner starts no `confirm` on a root whose cursor it
refuses, since the build's `campaign confirm` reads the cursor without
that check and writes it again: a new suspect line starts none, and a
root whose queued jobs or failed `confirm` call for one records
`confirmation` `failed` with the refusal, or stays `held` with the
refusal as its reason, and tries again after one
stint.
It reads the root's files as plain
files: a symlink there is an error, and so is a `confirm/confirmed` of
more than 64 bytes. A count above the list's complete
lines, or a list that no longer starts with the last stored copy, keeps
the root and its stored objects as they are and is named under
`upload_error`. It uploads the snapshot when its
digest differs from the `receipt` in `uploads/<campaign>/`: the receipt is
removed before the first local copy changes, the suspect list and the
findings are stored before the status, and the receipt is written after
all three puts succeed. A failed upload is tried again at the next pass
and named under `upload_error`.

The runner deletes a root, whole, when all of these hold:

- this runner created the root on this instance, it is not the current
  root, and no `confirm` of it ran or started during the pass;
- the build the host is assigned is known, from a read of `current.json`
  or the stored copy, and is not the root's build, also when the runner
  applies the pass's result;
- the root's last `confirm` exited 0 and left no admitted job queued;
- `confirm/confirmed` counts every complete line of `suspects.jsonl`;
- `campaign findings` lists every finding resolved and no release
  blocker;
- the three stored objects have the SHA-256 of the runner's local copies
  under `uploads/<campaign>/`; a missing or differing object is stored
  again first, and a check that fails is named under `upload_error` and
  keeps the root.

A root that holds no `sweep.json`, no `suspects.jsonl` and no `confirm`,
such as one whose sweeps never started, needs only the first two
conditions.

The runner first takes the root directory's lock, the one
`campaign sweep` holds on its root, and the lock of `confirm/state`, the
one `campaign` commands that write findings hold, and keeps the root
while another process holds either. Under both locks it compares the
metadata of `sweep.json`, `suspects.jsonl`, `confirm`, `confirm/confirmed`,
`confirm/state` and every directory below it with what the store pass saw
before it read the root, and keeps the root when any differs. A file below
`confirm/state` rewritten in place is not seen. Still under both locks, it
marks the root `deleting` in `state.json` and renames the root to
`.trash-<campaign>`. The mark is final, also across restarts. The runner
then renames the root's local copies the same way, removes both trash
entries, removes the root's `confirm/<nonce>/` cgroup, and drops the root
from `state.json`; `state.json` refuses a mark on the current root or on
a root whose confirmation is unfinished. A runner that starts finishes the
deletion of every marked root whose recorded instance id equals this
host's, and every pass removes `.trash-*` entries. A marked root recorded
under another instance id stays in `state.json`, and its build stays on
disk.
After it has read `current.json` once, the runner deletes every
`builds/<build>/` directory that no remaining root names and that is
neither the assigned build, the build of the stored copy, the last
fetched build, the build being fetched nor the build a running profile
probe asks, and every `.fetch-*` directory
no fetch is using. A poll that ends a store pass first takes a read of
the documents that has returned, so the pass keeps the build that read
names; a read that returns in a later poll can name a build the pass
removed, which is then fetched again. It leaves an entry under `builds/` whose name is no
SHA-256. A removal that fails, or a listing of `assignments/` or `builds/`
that fails, is named under `cleanup_error` and tried again at the next
pass; a failed listing removes nothing from that directory in that pass.
A `builds/` that fails the private-directory check, a link in its
place included, is named there the same way, and the pass removes
nothing under it.
The sweep continues. The bucket keeps every object.

Leave the `builds/<build>/` directory of every root in `state.json` on
disk: a root is swept and confirmed with its own build, and the runner
removes the directory, as above, once no root names it.

### Clear a failing build's roots from a host

A build whose runs fail leaves each host with roots whose findings stay
unresolved, so the fifth condition above keeps those roots and their
`builds/<build>/` on disk after the assignment has moved on. Resolving a
finding because its build was replaced is a retention decision, and it
releases evidence: once every finding of a root is resolved and the
other five conditions hold, the runner deletes the root with every
bundle under it. The bucket keeps the root's three stored objects,
`suspects.jsonl`, `findings.json` and `status.json`, and holds no
bundle. Before you resolve a finding, copy off the host each bundle a
person still needs. Leave unresolved each finding that still waits for
triage or that should block a release; its root then stays. Only a
`resolved` disposition meets the fifth condition.

`sim-host retire` does the step. Run it as `sim` on the host, one root
and one finding at a time, while the runner keeps running: it takes no
lock of the state directory. `STATE` is the runner's `--state` and
`BUILD` the failing build's SHA-256. The runner replaces a
`builds/<build>/` only for the build `current.json` names, under another
binary digest or behind a failed check. Where that build is `BUILD`, a
replacement between a check of `retire` and the command it starts makes
that root's listing fail, exit 1, or leaves `dispose` unstarted, exit
10, or starts the binary now in place. A call that checks the build
while its tree is being replaced exits 2 with
`build <BUILD> is not on disk`. A second run starts the binary now in
place.

1. List the roots the step may clear, with their findings. The command
   writes nothing:

   ```sh
   sim-host retire --state "$STATE" --build "$BUILD"
   ```

   It reads the instance id as `run` does, ahead of every other check.
   It requires a state directory that is private to the user who runs
   it, by the check `run` makes on its own `--state`, and creates
   nothing there. It holds `builds/`, `builds/<build>/`,
   `builds/<build>/archive/`, `assignments/`
   and `roots/` under it to the same check, each where it stands, ahead
   of every read of a file under them. It
   checks `builds/<build>/` against the build's own `record.json`, as
   the runner does before it starts a build's binary, and refuses a
   `record.json`, an `archive/build` or a `campaign` that another user
   can change, by its path, as
   [Fetching a build](#fetching-a-build) states; the check compares
   the files with the host's own record and does not authenticate the
   record. It then reads `state.json`, which it refuses by the same
   rule for a file that another user can change, and the copy in force
   that `state.json` names, which it holds to its digest. It prints one
   JSON document:

   | Member | Meaning |
   | --- | --- |
   | `build` | the build given |
   | `assigned` | the build the copy in force names |
   | `instance` | this host's instance id |
   | `roots` | one row for each root of the build that this instance created, other than the current root and a root marked `deleting`: its `campaign`, its `confirmation` and `pending` from `state.json`, and under `listing` the document the build's own `campaign findings` printed for the root's `confirm/state` |

   A root of another instance is left as it is, and while it names the
   build, the build stays on disk. A root with no `confirm/state`
   directory and no confirmed line has the listing of no finding. A
   root's `confirm/state` is listed only where it is a directory
   private to this user, reached through no link, by the same check: a
   linked `roots/<campaign>/confirm` would list another root's
   findings. The directories `campaign` makes for a root under the
   unit's umask of 022 pass. A root
   whose listing fails carries `error` in place of `listing`, the other
   roots are still listed, and the exit is 1: leave that root. The
   health record names the same error under `upload_error` for a root
   that holds a `sweep.json`, since the store pass lists that root the
   same way. Three errors are `retire`'s alone: a listing that lacks
   its `findings` or its `release_blockers` array, or holds one as
   another type, which the store pass reads as unresolved; the error of
   a root without `sweep.json`, of which the store pass takes no
   snapshot; a root past the document's total; and
   `a stop was requested, so no command of the build was started`, for
   each root whose listing `retire` reached after it had seen a SIGTERM
   or SIGINT. A signal that comes behind that look meets a started
   command. `retire` ends a command that still runs at its next look:
   a cut listing is an error of its
   row, and a cut `dispose` is exit 10. A command that has ended by
   then keeps its outcome. The listings of one document
   hold at most 268,435,456 bytes together, the bound of one listing.
   A listing that `retire` rejects, such as one without its two
   arrays, counts no byte toward the total.
   The root whose listing takes the total past that figure, and each
   root behind it, carries an `error` that names the bytes held and the
   figure, no command starts for a root behind it, and the exit is 1.
   The `error` ends with the command that lists that root by itself,
   the build's own `campaign findings` on the root's `confirm/state`.
   Run it as `sim` only behind a call of step 1 that printed its
   document, since the command makes none of the checks of step 1;
   step 2 takes such a root as it takes any other. Each row
   under `findings` of a listing holds the finding's `id`, `resolved`,
   true or false, `blocker`, true while the finding counts against a
   release, which an unresolved violation, panic or abort does by
   default, and `dispositions`, the finding's numbered decisions with
   the latest last. `resolved` shows the latest decision alone. Keep
   this listing: after each call of step 2, whatever its exit, the next
   listing is compared with it. A finding
   whose row holds no `resolved` member names a record the listing could
   not verify; `dispose` does not resolve it, and its root stays until a
   person has read it.

2. Dispose one finding you reviewed, with `CAMPAIGN` the root's name in
   the listing, `ID` the finding's id and `COUNT` the number of entries
   under `dispositions` of that finding's row in the listing you
   reviewed, 0 for an empty array:

   ```sh
   sim-host retire --state "$STATE" --build "$BUILD" --root "$CAMPAIGN" --finding "$ID" --dispositions "$COUNT"
   ```

   The command makes the checks of step 1 again, refuses a root that
   step 1 does not list, and refuses a root whose `confirm/state` is no
   private directory reached through no link, a missing one included.
   It refuses a root whose `confirm/confirmed` step 1 refuses, by the
   same check and with the same line. It then runs the build's
   `campaign findings` on that root's
   `confirm/state` once more, directly ahead of the write, and compares
   the number of the finding's `dispositions` in that listing with
   `COUNT`. Where they differ, it starts no `dispose` and exits 15. A
   listing that holds more entries than `COUNT` shows that an
   entry was added since your listing, a `harness` or a
   `release-blocker` that another person recorded, which a `resolved`
   would clear, or the `resolved` of an earlier call of yours that
   landed. A listing that holds fewer shows that the call named a
   count this finding's history never held, such as the count of
   another finding's or another root's row, since a history only
   grows. A repeat behind an exit 10, 12, 13 or 14 names the same
   `COUNT` as the first call, so a call that landed is not written
   twice. The comparison narrows the time in which another person's
   decision goes unseen and does not close it. What is left is the time
   between that read of `retire` and the write of `dispose`, two
   commands of one call: `dispose` appends its entry whatever the last
   one is, and it takes no expected count to compare under its lock,
   since `retire` starts the retired build's own `campaign`, which
   knows no such option. The listing behind exit 0 shows whether that
   time was used: the finding's `dispositions` then hold more entries
   than `COUNT` and one, with another entry between the first `COUNT`
   and the `resolved` of this call, as the row of exit 0 says.

   Where the counts agree, the command starts the
   build's own
   `campaign dispose` once, on that root's `confirm/state`, whose path
   it builds from the root's name in `state.json`, with the disposition
   `resolved` and the evidence `the assignment moved to build` followed
   by the build the copy in force names. The evidence marks the finding
   as retired with its build and not as fixed. The command prints what
   `dispose` printed, each line on the stream `dispose` wrote it to.
   Where one of its own two streams cannot be written, it keeps the
   exit below and, where standard error still takes it, prints
   `sim-host retire: the output of campaign dispose was not passed on: `
   and the cause: the exit then tells how `dispose` ended, and the
   disposition it printed is read from the next listing. The
   read and the write are two acts: while the runner runs, another copy
   can take force between them, and the evidence names the build the
   copy held at the read.

   | Exit | What to do |
   | --- | --- |
   | 0 | `dispose` printed the disposition it recorded. List the root again, as after exit 10: the finding's `dispositions` hold `COUNT` and one entries, the last a `resolved` with the call's evidence. Where they hold more, an entry was written between the read of `retire` and the write of `dispose`, or behind that write. Read every entry added since that listing, not the last one alone: a `harness` or a `release-blocker` among them is a decision a person reads. Where such an entry stands ahead of the `resolved` of this call and that `resolved` is the finding's last entry, this call has cleared that decision: append the decision again with the build's own `campaign dispose`, directly behind a listing that still shows this call's `resolved` last, and read whether it landed ahead of the root's `deleting` mark, as the paragraph on a `resolved` recorded in error below says. Where an entry stands behind the `resolved` of this call, a later decision is in force: append nothing, and a person reads the finding's whole history |
   | 2 | `retire` refused the call and started no `dispose`; no disposition was written. Its line on standard error names the cause: the state directory, or its `builds/`, `builds/<build>/`, `builds/<build>/archive/`, `assignments/` or `roots/`, is not private to this user, the instance id, `state.json`, the copy in force or the build's files did not read or failed their check, the copy in force names `BUILD` or `state.json` names no copy, the root is not one that step 1 lists, the root's `confirm/confirmed` is refused, the listing ahead of the write failed or holds no one row of the finding with its `dispositions`, `retire` had seen a SIGTERM or SIGINT at its last look ahead of a command of the build, or, in the first form, the document could not be written to standard output, which can hide a root whose listing failed. The exit is 2 also where the refusal's own line could not be written. While the copy in force names `BUILD` the host has not moved, and the runner keeps a root of the assigned build: wait until the host sweeps another build, then go back to step 1. Where `state.json` is missing or names no copy, or the line reads `build <BUILD> is not on disk`, check that `STATE` is the runner's `--state` and `BUILD` the build of step 1's listing, its `build` member |
   | 15 | the listing that `retire` read ahead of the write holds another number of `dispositions` for the finding than `COUNT`; no `dispose` started and no disposition was written. The line on standard error reads `sim-host retire: finding <ID> of root <CAMPAIGN> holds <N> dispositions and the call names <COUNT>; no disposition was written`. Run step 1 again. Where `N` is above `COUNT`, read every entry of the finding's `dispositions` behind the first `COUNT`: a `resolved` with this procedure's evidence is an earlier call that landed, and the finding needs no further call; a `harness` or a `release-blocker` is a decision a person reads first. Where `N` is below `COUNT`, the call named a count that this finding never held: check `STATE`, `BUILD`, `CAMPAIGN` and `ID` against the listing and read the finding's whole row. Call again with the number of that row's `dispositions` only behind that reading |
   | 12 | `dispose` exited 2: it refused the call, such as an unknown finding or an evidence text it does not take: correct the call and run it again |
   | 13 | `dispose` exited 3 (`another process holds the state directory lock`): another process holds the lock of the root's `confirm/state`, such as a `confirm` of the root or the runner deleting it: list the roots again after the runner's next pass, and skip a root the runner has removed |
   | 14 | `dispose` exited 4: it holds, such as on a record under the root's `confirm/state` that does not read or verify. A hold can come ahead of the write or behind it, so whether the disposition was written is unknown: read the line `dispose` printed, then list the root again and compare the finding's `dispositions`, as after exit 10 |
   | 10 | `dispose` ended any other way: another code, a signal, a stop request, a wait of 600 seconds that ran out, output past its bound or a pipe held open, or a start that failed. The line of `retire` on standard error names the cause, and where `retire` ended `dispose` itself or gave up on its output, it prints nothing `dispose` wrote. Whether the disposition was written is unknown: list the root again and compare the finding's numbered `dispositions` with the listing from before the call. `resolved` shows the latest decision alone, so it does not tell. Where no entry was added, nothing was written and the call may be repeated with the same `COUNT`; each call that lands appends one entry, a `resolved` with the call's evidence. Read every entry added since the kept listing, not the last one alone: where one of them is a `harness` or a `release-blocker`, a person reads that decision first. A listing that fails, or a row with no `dispositions` member, settles nothing: leave the root |
   | killed by a signal | `retire` itself ended by a signal it does not handle, such as SIGKILL, and the shell shows 128 plus the signal's number. A `dispose` it had started gets SIGKILL with it, ahead of its write or behind it, so whether the disposition was written is unknown: list the root again and compare, as after exit 10. SIGTERM and SIGINT do not end `retire` this way: seen at the last look of `retire` ahead of the start of `dispose` they give exit 2. Behind that look they meet a started `dispose`: `retire` ends one that still runs at its next look, which is exit 10, and a `dispose` that has ended by then keeps the exit this table gives its code |
   | 64 | the command line was refused: `--build` takes 64 lowercase hex digits, `--root`, `--finding` and `--dispositions` come together, the last a whole number, and no flag takes an empty value, which an unset `STATE` or `BUILD` gives |

   The first form exits 0 with every root listed, 1 where a root's
   listing failed, and 2 and 64 as above.

3. After each `confirm` of the root has ended, read
   `roots/<campaign>/confirm/confirmed` and the count of complete lines
   of the root's `suspects.jsonl`, and only then list the roots again,
   as step 1 does. The count is read first, as the store pass reads it,
   so a count that covers every line was written before the listing
   was read. A root whose `confirmation` is `backlog`, or whose
   `pending` is true, can still run queued jobs, and a later `confirm`
   of it can record more findings. The root is clear when its
   `confirmation` is `idle`, its `pending` is false, the count read
   first, where an absent count is 0, equals the number of complete
   lines of its `suspects.jsonl`, and every row of the listing read
   behind it is resolved. A root whose count is short still waits for
   a `confirm`, which can record a finding. A count above the lines is
   an inconsistency and clears nothing: the store pass keeps such a
   root and names it under `upload_error`. Once the runner has deleted every root that
   names the build and then `builds/<build>/`, the command exits 2 with
   `build <BUILD> is not on disk`. That line marks the finished step
   only for the `STATE` and the `BUILD` that a listing of step 1
   proved, the state directory that listing read and its `build`
   member, kept unchanged since, and only beside a second fact: no root
   under `.roots` of that `STATE`'s `state.json` names `BUILD`, a root
   of another instance and a root marked `deleting` included. A
   mistyped `BUILD` prints the same line, and so does a `STATE` that
   holds no such build, so neither line nor fact says anything for a
   value that no listing of step 1 printed.

A `resolved` recorded in error stands until a later disposition of that
finding, `harness` or `release-blocker`, which the build's own
`campaign dispose` appends;
[the supervisor's guide](../../crates/campaign-supervisor/README.md)
states what each decision does. A later disposition helps only while the
root stands: once every finding of a root is resolved, the next store
pass can mark the root `deleting`. The mark is final, and the runner
then removes the root without reading its findings again, also where a
disposition was appended behind the mark. So read whether the
correction landed in time: list the roots again, as step 1 does, behind
the correcting `dispose`. It landed in time where the root is still
listed, with the correction as the last entry of the finding's
`dispositions`, and `.roots` of `state.json` holds the root with
`deleting` false. It came too late only where a read of the same
`STATE`'s `state.json` that succeeded, behind the correcting `dispose`,
shows the root marked `deleting` or shows no entry under the root's
name from step 1's listing: the root and its bundles go, and the
bucket's `findings.json` of the root holds the listing of the last
store pass, which may show the finding resolved. A refused listing, a
listing without the root's row or a row with `error` settles nothing
while that entry stands unmarked: list again, and write no second
correction before the finding's `dispositions` have been read.

The step writes dispositions under each root's own `confirm/state` and
nothing else. A later store pass stores the root's new findings, and the
runner then deletes the root and, once no root names it, the build, when
all six conditions above hold, the assigned build among them. A root
that has left the listing and `.roots` of `state.json` is gone. The
bucket keeps every object.

## Run a stored suspect line again

A suspect line names the `build`, `campaign`, `profile`, `run` and
`counts` of a run, and under `memory` the limit in bytes that the sweep's
`--memory` configured for its worker. Take the line itself, from
`roots/<campaign>/suspects.jsonl` in the bucket: the `rerun` of a report or
of an event holds no `memory`. On any host of the pinned image, with `jq`
on `PATH`:

1. Download the build and check both parts against their records before
   anything runs:

   ```sh
   [ -n "${BUILD:-}" ] &&
     aws s3api get-object --bucket "$BUCKET" --key "builds/$BUILD/archive.tar" archive.tar &&
     aws s3api get-object --bucket "$BUCKET" --key "builds/$BUILD/campaign" campaign &&
     tar -xf archive.tar &&                             # makes ./archive
     HELD=$(sha256sum archive/build) && [ "${HELD%% *}" = "$BUILD" ] &&
     REVISION=$(jq -er .record.provenance.revision archive/build) &&
     aws s3api get-object --bucket "$BUCKET" --key "commits/$REVISION.json" commit.json &&
     [ "$(jq -er .build commit.json)" = "$BUILD" ] &&
     SUM=$(jq -er .campaign commit.json) && [ -n "$SUM" ] &&
     HELD=$(sha256sum campaign) && [ "${HELD%% *}" = "$SUM" ] &&
     chmod 0755 campaign &&
     echo "build $BUILD checked: the build record and campaign match; campaign verifies the archive's other files at each use" ||
     { echo "build ${BUILD:-} is NOT checked" >&2; false; }
   ```

   The block ends at the first download or check that fails, an empty
   `BUILD` first, and at a sum that cannot be read or that the record leaves
   empty. It then writes `build <BUILD> is NOT checked` to standard
   error and returns 1, which ends a script that runs under `set -e`. It
   prints the line `build <BUILD> checked` only when every download and
   check passed. Run `campaign` only after that line. Without it the binary
   is unchecked, also where an earlier run left its execute bit set. The
   block hashes the build record `archive/build` and `campaign`; `campaign`
   verifies the archive's other files at each use. The checks find a binary
   or a build record that differs from the records in the bucket; they do
   not authenticate the records.

2. Take a delegated cgroup as
   [Host requirements](../../crates/campaign-supervisor/README.md#host-requirements)
   of the supervisor's README makes it, and keep the `CAMPAIGN_CGROUP_ROOT`
   that it exports: the empty group made for the campaign, and not the group
   that holds the shell. `admit` and `dispatch` take the root from there or
   from `--cgroup-root`, and standing in the cgroup names none.
   Configure a fresh state directory as step 3 of
   [Run a supervised campaign](../../crates/campaign-supervisor/README.md#run-a-supervised-campaign)
   describes, with the checked `./campaign` and with these values in place
   of step 3's:

   - `tree_memory`: the line's `memory`. A line that an earlier build wrote
     holds none: take the `memory` of the assignment that the host swept
     under in that stint.
   - `processes`: that of the same assignment. No line holds it, and the
     host keeps no earlier assignment.
   - `memory`: at least `(slots + reserve_slots) * tree_memory`. Step 3's
     8 GiB is too little for its two slots once `tree_memory` passes 4 GiB.
     Each finite memory limit from the delegated cgroup upwards has to stand
     above that sum: what the README's requirements say of the cgroups above
     it holds for its own limit too.

   Go on only where `configure` succeeded. Where neither the line nor the
   assignment of its stint gives a value, take that one from the assignment
   in force, name it with the result and call the run approximate.

   `memory` is the limit that was configured and not the cause of an end:
   the kernel also kills a worker for the pressure of a cgroup above its
   own. Under step 3's 2 GiB a run that needs more than the sweep's limit
   can pass, as it can on the host, where the configuration that `confirm`
   installs gives 2 GiB too; such
   a pass says nothing of the smaller limit. Under the same figure a run can
   still end otherwise than in its sweep: an attempt's limit covers the
   launcher beside the worker, and its fresh process holds nothing of the
   runs ahead of it in the sweep's batch.

   Then admit the line's run and dispatch it:

   ```sh
   ./campaign admit --state "$STATE" --archive archive --campaign "$CAMPAIGN" \
     --profile "$PROFILE" --run "$RUN" --set KEY=COUNT   # one --set per count
   ./campaign dispatch --state "$STATE" --archive archive
   ./campaign status --state "$STATE"
   ./campaign findings --state "$STATE"
   ```

The job's seed is the line's `seed`, since admission derives it from the
same archive, campaign, profile, run and counts. The state directory is a
fresh one because a job that stands in a directory with its result is not
run again: `admit` answers with that job. Read in `status` that an attempt
ran and how it ended, and not the findings alone: a run that passed leaves
none, and one that was killed at its limit can leave none. A suspect line is
what a sweep saw and no finding yet; a run that fails here with a finding
records it. `admit` refuses a control
profile's run and a history whose expected result is not a pass, as step 2
of that README section states.

## `report`

`sim-host report --bucket NAME [--build ID]` reads its clock once to judge
the ages of host records and root snapshots, then every `roots/<campaign>/` prefix and every host record under
`hosts/`, in key order, and then the publisher's record and the watch's
stored report, through the `aws` CLI, and prints one JSON
document. Reading the roots first means a host whose first record and
snapshot land between the two listings has its record read. It reads the
clock again after each root's `status.json` download and after each host
record's download, and checks a `written` ahead of the clock against that
later reading. It reads the clock once more after the download of the
publisher's record and after that of the watch's stored report, and
judges each one's age and a `written` ahead at its own reading. It reads
at most one `status.json` per root, so it
prints the same totals however often it runs, and a host that stopped
contributes its last snapshot. For fixed bucket contents and fixed clock
readings its output is byte-equal under any listing order. It feeds no
admission, credit or state directory.

`--build ID` takes a build's SHA-256 in 64 lowercase hex digits, the
`build` of `current.json` or of a commit record; any other value exits 64.
The totals, root rows and per-root flags then cover that build's roots
alone. Four kinds of flag stay global and can set the exit code under any
`--build`: every host flag, from the host section below; the `publisher`
and `watch` flags and a `missing` flag for either of their records; a `missing` flag
for a root whose `status.json` is absent, not read, unparseable or
contradicts its root; and a `missing` flag for a root of another build
whose `host`, `written` or `stint_seconds` is unusable. A build that no
root names raises `missing` with a `root` of `null`.

Replace `sim-host` where `report` and `watch` run before hosts sweep a
build whose `campaign sweep` can exit 1 for `unreached` or `no_window`.
That exit sets `alarm` in the host record. An older reporter shows
`unhealthy` with `alarm` in `reasons` for a fresh, valid record while the
host is running. A fresh stopped record shows `stopped`; a stale record
shows `silent`. The updated reporter flags `unreached` and `no_window` on
the root independently of the host state.

The document holds `format` (1), `builds`, `roots`, `hosts`,
`host_counts`, `publisher`, `watch`, `flags` and `exit`, the exit code below.

- `builds` holds one entry per build, and no field adds across builds:
  `roots`, `hosts` (distinct instance ids, `unknown` when a root names
  none), and the sums over the build's roots of `runs`, `uncredited`,
  `suspects`, `replays`, `missed_controls` (`controls.missed` of
  `sweep-status`), `missed_histories` (`histories.missed`), `elapsed_s`,
  `cpu_usec` and `capacity_usec`; `pass`, the passes of unalarmed roots,
  and `unproven`, the passes of alarmed roots; `runs_per_s`, summed runs
  over summed `elapsed_s`; `cpu_share`, summed `cpu_usec` over summed
  `capacity_usec`; `unconfirmed`, the sum of its roots' `unconfirmed`,
  which prints `unknown` unless every root of the build supplies one,
  where each other sum adds the roots that supply a value;
  and `commit`, the commit id its roots' envelopes name. `commit` prints
  `unknown` with no flag when no root names one, and `unknown` with
  `missing` when its roots name different commits or one names a value
  that is no commit id of 40 or 64 lowercase hex digits. Each root contributes its own sweep time, so
  `runs_per_s` is the rate of one root-second of sweeping, weighted by
  each root's `elapsed_s`. Aggregate host-set throughput needs a shared
  wall-clock interval, which this figure does not measure.
- Each build's `failures` groups its suspect lines by profile and `key`.
  Each group holds `count`, the sum of that key's `suspect_keys` count in
  each root that lists it, `roots`, the roots that saw it, and `rerun`, the
  campaign, profile, run and counts of one listed line, the lowest
  campaign and run, for [running it again](#run-a-stored-suspect-line-again).
  `count` is a lower bound: a root whose list holds a line that its
  `suspect_keys` map does not count yet adds 0, because the sweep appends
  a line before it counts the suspect. A missing profile or `suspect_keys`
  map still prints `unknown` and raises `missing`.
  `unkeyed` lists the campaign, profile, run and counts of each line
  without `key`, which a sweep of an older build writes.
  A root binds one set of counts, so the report reads a line only when
  its `counts` equal the `counts` of its root's `sweep-status`, and every
  `rerun` and `unkeyed` entry prints those. A root whose `sweep-status`
  holds no `counts` of whole numbers under printable names lists none of
  its lines. One root adds at most 65,536 keys to `failures` and 65,536
  lines to `unkeyed`; a further line of a key the root already lists
  still counts.
- Each build's `findings` lists every object row of each `findings.json`
  whose `findings` array holds at most 65,536 rows, with its root, `id`,
  `resolved` and `disposition`, the decision of its latest disposition or
  `null` for a row with none. A held row prints `held` and `held_code`,
  `resolved` as `unknown` and `disposition` as `null`, and raises `held`.
- `hosts` holds one row per instance, by instance id, with its `state`
  and, from its record, `phase`, `reasons`, `reason`, `build`, `root`,
  `share` (the stint's CPU share), `written` and `stint_seconds`, plus
  `error`, `null` for a classified record. `reasons` holds the reasons
  `status` gives the record at its age, each with the record's text for
  it as [Health and `status`](#health-and-status) states, and the report's
  own reason when
  the record's stint length is absent or out of range. A value the
  record lacks prints `unknown`. A text in a row longer than 4096 bytes,
  such as a record field, a reason or an error that quotes one, prints
  as `a text of N bytes`. A `missing` row prints `unknown` for
  every record field and names its cause under `error` and `reasons`.
  `host_counts` holds one count per state: `active`, `degraded`,
  `missing`, `silent`, `stopped` and `unhealthy`. `--build` leaves both,
  and the host flags, as they are. A valid stint length is 1 to
  4294967295 seconds, the assignment's range. Each host takes the state
  of the first rule that matches:
  1. A key under `hosts/` whose instance part is no instance id raises
     `missing` with the key and no row; the report reads it from the
     listing alone. The key `hosts/` itself, a folder marker, is skipped.
  2. A record past the 1 MiB health bound, which the report flags unread,
     one that is no JSON object, does not parse, names no instance or
     another instance than its key, or is written more than 300 seconds
     ahead of the report's clock as read right after its download is
     `missing`, exit 1. A record the listing showed and the read found
     gone counts as no record.
  3. A record with a valid stint length that is older than two of them is
     `silent`, exit 2, in any phase. A `written` up to 300 seconds ahead
     is age 0.
  4. A record in phase `stopped` with a valid stint length and a
     `written` is `stopped`: listed with no flag and not counted active.
  5. Every other record takes the verdict `status` gives it at its age:
     critical is `unhealthy` (exit 2), warning is `degraded` (exit 1) and
     ok is `active`. A record with no valid stint length is `unhealthy`
     at any age, in any phase.
  6. A host with no record whose newest root snapshot is at most two of
     that snapshot's stint lengths old is `missing`, exit 1. A host with
     only older snapshots and no record has no row and no flag.

  A planned restart reads as `stopped` and then as the new runner's
  state, with no flag, while the stored records' `written` stays within
  two stint lengths; the stop itself counts, because the last running
  record stays stored until the `stopped` record lands. A host that stops
  and does not return turns `silent`. A runner that fails in a stint,
  exits 1 and restarts in a loop stores a `starting` record and then a
  `stopped` record in each run, so it reads as `active` or `stopped`
  with no flag; the `reason` of its `stopped` row names the error. An
  operator retires a host,
  stopped or dead, by deleting `hosts/<instance-id>/health.json`. The
  host shows as `missing` until its newest snapshot is older than two
  stint lengths, and then it has no row. Its roots stay in the totals. A
  runner of a binary that stores no record shows as `missing` while it
  uploads snapshots and no record is stored for its host, so the host
  flags hold only once every runner stores its record. A host returned
  to such a binary keeps the last record its newer binary stored, which
  reads `stopped` and then `silent` once it is older than two stint
  lengths. To have that host read `missing` instead, delete its
  `hosts/<instance-id>/health.json` after `systemctl stop` and before the
  older binary starts.
- `publisher` holds the publisher's record as the report read it, after
  the hosts: `head`, `interval`, `outcome`, `reason` and `written` from
  the record, `stale`, and `error`. The record takes the first rule that
  matches:
  1. A bucket with no `publisher.json` prints `error` as `null` and every
     other member as `unknown`, and raises no flag: a publisher of an
     earlier binary stores none.
  2. A record past 1 MiB, one that is no JSON object, does not parse or
     holds bytes that are no UTF-8, one whose `format` is not 1, whose
     `written` is absent or more than 300 seconds ahead of the report's
     clock as read right after its download, whose `outcome` is none of
     `running`, `published`, `current`, `skipped`, `refused` and `failed`,
     or whose `interval` is absent, `null` or no whole number raises
     `missing`, exit 1, with a `root` of `null`. Its row names the cause
     under `error` and prints every other member as `unknown`.
  3. Every other record prints its members, with `error` as `null`.
     `stale` is true once the report's clock, as read right after the
     record's download, passes `written` by more than twice the `interval`
     plus 120 seconds; a `written` up to 300 seconds ahead is age 0, and
     an `interval` outside 1 to 4294967295 prints `stale` as `unknown`.
     The record raises `publisher`, exit 2, when its `outcome` is
     `refused`, `skipped` or `failed`, at any age and any interval, or
     when `stale` is true. The flag follows the record the bucket holds:
     a refused, skipped or failed pass raises it from the put of that
     outcome until a later put succeeds, which the next pass's first
     `running` record is, about one `--interval` later. A pass that fails
     behind a long wait, such as a fetch that waits its 600 seconds, reads
     `running` for that wait once its first record is stored.

  A watch cycle reads no publisher's record: the document it stores
  holds no `publisher` member and no `publisher` flag.
- `watch` holds the watch's stored report, `reports/latest.json`, as the
  report read it after the publisher's record: `interval`, `seconds` and
  `written` from beside its document, `stale`, and `error`. The report
  downloads the object whole, up to 1 GiB, and takes the first rule that
  matches:
  1. A bucket with no `reports/latest.json`, one no watch has reported
     to, prints `error` as `null` and every other member as `unknown`,
     and raises no flag.
  2. An object past 1 GiB, one that is no JSON object, does not parse or
     holds bytes that are no UTF-8, one whose `written` is absent or more
     than 300 seconds ahead of the report's clock as read right after its
     download, whose `seconds` is no number from 0 to 4294967295, or whose
     `interval` is `null` or of another type than a whole number raises
     `missing`, exit 1, with a `root` of `null`. Its row names the cause
     under `error` and prints every other member as `unknown`.
  3. A stored report that holds no `interval` member, which a watch of an
     earlier binary stores, prints `interval` and `stale` as `unknown`,
     and one whose `interval` is outside 1 to 4294967295 prints that
     number and `stale` as `unknown`. Neither raises a flag.
  4. Every other stored report prints `stale`, true once the report's
     clock, as read right after the object's download, passes `written` by
     more than twice the `interval` plus the whole seconds of `seconds`,
     the stored cycle's length; a `written` up to 300 seconds ahead is
     age 0. A stale one raises `watch`, exit 2.

  The flag says that the watch's last stored report is late. The watch
  stores one report a cycle, before its event writes, so a stored report
  shows that a cycle reached its report put and says nothing of the steps
  behind it. A running watch passes the bound where a cycle fails ahead
  of its report put, or where the time from one report put to the next,
  the stored cycle's later steps, one `--interval` and the next cycle up
  to its put, takes more than two intervals and the stored cycle's
  length. The age compares the watch's wall clock with the reporter's, as
  the publisher's does. The document a watch cycle stores holds no
  `watch` member and no `watch` flag: the watch stores `interval`,
  `seconds` and `written` beside that document. A stored report stays
  in the bucket when its watch stops or is retired, and `report` keeps
  flagging it under any `--build` once it passes its bound. To retire a
  watch, stop and disable its unit and then delete `reports/latest.json`
  from the bucket. A put the watch sent before it stopped can store the
  report again, so read the key once more after the store's wait for a
  put, and delete a report that returned. A report that returned and
  stays raises `watch` once it passes its bound, as the report of a
  stopped watch does, although the watch is retired.
- `roots` holds a row per root of a listed build: `build`, `host`, `stint`,
  `written`, `stint_seconds`, each summed value, `pass`, `alarmed`,
  `confirmed` and `unconfirmed`. `confirmed` is the envelope's count: how
  far `campaign confirm` has read the suspect list, and no count of runs
  that passed. `confirm` also passes each line for which it starts no job,
  a suspect of a control or of a history whose expected result is not a
  pass; the archive's worker lists each profile with its `class` and, for a
  history, `expected`. So a failure group with no finding is neither a pass
  nor a refusal. No number of these lines is kept: a runner that is killed
  between the move of the cursor and its own record would lose some.
  `unconfirmed` is the number of complete lines of the
  stored suspect
  list past that count, lines the report cannot parse included. The
  runner stores the list before the status, so the list a report reads
  can be newer than the count: `unconfirmed` can overstate by the lines
  of an upload that followed the status. It does not understate the list
  as the report read it; an empty list that the report takes from the
  listing alone, for a root whose status counts no suspect key, can
  trail the status by the lines stored after the listing, which the next
  report counts. It prints `unknown` for an
  envelope without `confirmed`, for a list that cannot be read, and for
  a count above the lines read, which a listing older than the status
  gives. `unconfirmed` is a count: it raises no flag and sets no exit
  code. A
  root whose `status.json` cannot be read has no row and appears only
  under `flags`.
- `flags` lists each distinct flag once with its `root`, `flag` and a
  `detail` that names the value, object or profile:
  - `silent`, `unhealthy`, `degraded` and the host's `missing` for each
    host of that state, with a `root` of `null` and a `detail` that names
    the `host` and its `reasons`; a key whose instance part is no instance
    id raises `missing` with the `key` instead. The report's clock, read
    once before the `roots/` listing, judges the age of every host
    record and of every root snapshot.
  - `alarm` for a root whose `sweep-status` carries an `alarm` other than
    `null`. An `alarm` that is not text raises the flag with the detail
    `a value that is not text`.
  - `no_pass` for a root whose `sweep-status` carries `no_pass`, the
    profiles that earned nothing. The runner records the same sweep exit
    as the root's alarm.
  - `unreached` for a root whose `sweep_status.unreached` maps profile names
    to arrays of event-name strings within the limits under `missing`, with at
    least one nonempty array.
    The flag detail lists the nonempty arrays. Profile and event names longer
    than 242 bytes appear as `a name of N bytes`. An absent member, null, an
    empty object or an object with only empty arrays leaves the flags unchanged.
    A malformed member, including a top-level array or a number outside the
    `f64` range, raises `missing` instead.
    The runner records the sweep exit as the root's alarm. The build's
    `pass` sum keeps these passes unless `sweep-status` itself carries `alarm`.
  - `no_window` for a root whose `sweep_status.no_window` maps profile names
    to arrays of planned crash-window names, with at least one nonempty
    array. The member has the shape and the limits of `unreached`, with a
    budget of names of its own. The flag detail lists each nonempty array
    under `windows` beside its `profile`. A window name longer than 256
    bytes, and a profile name longer than 242, appears as
    `a name of N bytes`. An absent member, null, an empty object or an
    object with only empty arrays leaves the flags unchanged, and a
    malformed member raises `missing` instead. The runner records the
    sweep exit as the root's alarm, and the build's `pass` sum keeps these
    passes unless `sweep-status` itself carries `alarm`.
  - `other` for a profile whose `other` key counts more suspects than the
    lines it lists, at most eight.
  - `held` for a row of `findings.json` that carries a `held` other than
    `null`. A `held` that is not text prints `unknown`.
  - `blocker` for a root whose `findings.json` lists at least one id
    under `release_blockers`, with those ids as its `detail`.
    `campaign findings` lists there each finding that blocks a release
    and each held row, so a held row raises `held` and `blocker`. An
    entry that is no text prints `unknown` and raises `missing` beside
    the flag. The flag names the first 65,536 ids, and a longer array
    raises `missing` beside it.
  - `unresolved` for a root whose `findings.json` holds at least one row
    with `resolved` false, with those rows' ids as its `detail`. A root
    that no `confirm` has read stores no finding and no release blocker
    and raises neither flag.
  - `publisher`, with a `root` of `null`, for a publisher's record whose
    `outcome` is `refused`, `skipped` or `failed`, and for one that is
    stale; its `detail` holds the record's `head`, `outcome`, `reason`
    and `written` and the row's `stale`.
  - `watch`, with a `root` of `null`, for a stored report of the watch
    that is stale; its `detail` holds the report's `interval`, `seconds`
    and `written`.
  - `missing` for an absent or mistyped value, which adds to no sum and
    prints `unknown` in the field the document shows for it, where a
    `stint_seconds` outside the assignment's 1 to 4294967295, an array
    `no_pass`, `findings` or `dispositions` of more than 65,536 elements
    or a name array of `unreached` or `no_window` past that limit, and an
    object `profiles`, `unreached`, `no_window`, `suspect_keys` or `counts`
    of more than 65,536 distinct keys read as mistyped. The name arrays of
    one root's `unreached` object together may hold at most 65,536 names,
    and so may those of its `no_window` object. Repeated profile
    keys contribute only their last arrays. Exceeding the total raises `missing`
    for the field. The report also raises `missing` for an object that is absent,
    past its bound or unparseable, with its reason; for a root whose name
    holds a byte outside printable ASCII, whose `status.json` is flagged
    as not read and which costs no download or length read; for an
    envelope of another format or campaign, whose `build` is not 64
    lowercase hex digits, whose `host` is not the instance its campaign
    names, or whose `sweep_status` does not name the root's campaign; for
    a `written` more than 300 seconds ahead of the report's clock when the
    report read it, which then counts as no snapshot of its host; for
    suspect lines that do not parse, name another campaign, build or
    counts than their root's, carry no `key`, or pass the 65,536 keys or
    65,536 keyless lines one root lists, where a line whose `counts` hold
    more than 65,536 names does not parse; for a suspect list that ends in
    a record without its newline, which is left out; for a profile's keys
    that are counted with no listed line, and for those whose count is not
    a whole number, one flag each with the number of keys under `keys` and
    the lowest under `first`; for a `findings.json` without an array of at
    most 65,536 findings, which lists none of its rows; for a
    `findings.json` without an array of release blockers,
    a listing the runner's deletion rule reads as unresolved; for a
    `findings.json` row that is not an object, which the list omits; for a
    row without a text `id`, `resolved`, `dispositions` or a latest
    decision; for a `confirmed` that is no whole number and a `commit`
    that is no commit id; and, with a `root` of `null`, for a build sum
    past 2^64 - 1 and for a build whose roots name different commits.

A sum with values from some of its roots prints their sum, a sum with no
value from any root prints `unknown`, and `pass` or `unproven` of a build
with no root in that class prints 0. A build's `unconfirmed` prints no
partial sum: one root of the earlier envelope, which holds no
`confirmed`, leaves it `unknown` until that root's runner stores an
envelope with the count or the root leaves the bucket. A ratio prints `unknown` unless
every root of the build supplies both of its values.

The report's judgment differs from `status` in these rules: a snapshot
whose `written` or `stint_seconds` is missing raises `missing` with exit
1, a root's alarm comes from its uploaded `sweep-status` alone, and a
record written up to 300 seconds after the report's clock is judged at
age 0, where `status` prints the age and `stale` of a record written after
its clock as unknown and exits 2 with the reason `stale unknown`.
Host rules 2 to 5 above add the rest: a record's identity and its
stint length are checked, and a fresh `stopped` record raises no flag
where `status` exits 2.

`report` reads `status.json` first and the runner uploads it last, so the
findings a report reads are at least as new as the counts, and every key
the counts hold has its lines in the list the report reads. The listing is
older than every read. A listed length from 1 byte up to the object's
bound leads to a download, which reads the object as it is then. For a
root object the listing shows absent or empty, and for a host record it
shows empty, the report asks the bucket for its length again before it
answers. Four answers come from the listing alone: a listed length past
the object's bound, which is flagged unread with that length; a key under
`hosts/` whose instance part is no instance id; an empty or absent suspect
list of a root whose `status.json` holds no `suspect_keys` entry; and the
`status.json` of a root whose name holds a byte outside printable ASCII,
which is flagged as not read. A line stored after the listing under a key
that status lacks appears in the next report. The bounds are the report's
read limits: 256 MiB for `status.json` and `findings.json` and 1 GiB for
`suspects.jsonl`, and a download takes at most one byte past its bound.
The runner bounds the `campaign findings` output it stores as
`findings.json` and the `sweep-status` output inside `status.json` at 256
MiB each. It refuses to store a `status.json` past 256 MiB or a
`suspects.jsonl` whose complete lines pass 1 GiB; the refusal is named
under `upload_error`, and the root keeps its earlier stored objects and
its local evidence. A suspect list only grows, so a root past that bound
is refused at every pass and is never deleted; nothing recovers it on its
own. Keep the root and its build, and remove them only by an operator
step the owner approves.

A report makes one listing call per 1,000 objects under `hosts/` and under
`roots/`, one download for each nonempty host record within its bound, one
`status.json` download for each printably named root of every build, and
up to two more downloads for each root of a reported build; a root without
suspects costs two downloads. An object the listing shows absent or empty
adds at most one length read. The publisher's record costs one length
read and, when it holds 1 byte up to its bound of 1 MiB, one download, and
the watch's stored report one length read and one download of the whole
object, which holds the watch's last document. `--build` leaves the `status.json` downloads
in place, because rule 6 judges each host without a record by its newest
snapshot of any build. The calls run one after another, so a report's run
time grows with the number of roots the bucket holds, and `report` refuses
a `hosts/` or a `roots/` prefix of more than 1,048,576 objects. A stored
root stays under `roots/` until an operator deletes its
`roots/<campaign>/` prefix; `sim-host` lists, reads and writes stored
objects. Deleting the prefix with credentials that allow it shortens later
reports and takes that root out of its build's totals.

`report` exits 2 when any host is `silent` or `unhealthy`, any root is
flagged `alarm`, `no_pass`, `unreached`, `no_window` or `blocker`, or the
`publisher` or the `watch` flag is raised, 1 when any other
flag is set, 3
when a bucket listing fails or passes its bound, or a download, a length
read, the creation of the scratch directory or the signal handlers fail,
which prints no document, or when writing the document fails, which can
leave part of it written and its `exit` member differing from the process
exit, and 0 otherwise. A download that exits 0 and leaves no file counts
as failed. SIGTERM or SIGINT halts the bucket call in flight or the next
one, which fails that listing, download or length read: the report removes
its scratch directory and exits 3. The report removes that directory as it
ends on every path; when the removal fails, the directory stays under the
temporary directory and the document and exit code stand.

## `watch`

`sim-host watch --bucket NAME --state DIR [--interval SECONDS] [--cache-reserve BYTES]`
locks `watch.lock` in its state directory, runs one cycle, waits `--interval`
seconds (1 to 4294967295, default 300), and repeats until SIGTERM or
SIGINT, which end the wait at once and the cycle at its bucket call in
flight or before its next root; it then exits 0. It exits 2 when it
cannot start: another watch holds the state directory, the state
directory or the signal handlers fail, or the `events/failure-` listing
passes 1,048,576 objects. Each cycle that completes prints one JSON line
on standard output: `roots`, `read` (the roots read from the bucket),
`cached` (the roots folded from the cache), `calls` (the bucket calls it
made), `hosts_event` (the key of the event stored or found present, or
`null`), `failures` (the records created or found present), `waiting`
(the identities still due), `digest` (the key of the summary stored or
found present, or `null`) and `seconds` (the whole cycle). A line that
standard output refuses is dropped, and the cycle and the watch go on: the
cycle's report stands in the bucket. The publisher drops a refused pass
line in the same way, behind its record. A cycle that
fails prints its error on standard error and no line. Before the failed
call it can have replaced `reports/latest.json`, stored its host event
and saved the open alerts, and created some failure records; no printed
line names those keys, and they stay stored. The first cycle's
`calls` also count the `events/failure-` listing and the day's summary
put, so a check that the cache serves roots reads `read` and `cached`.

Before its first cycle can run, the watch lists `events/failure-` to
learn the known failure identities; a bucket error on that listing is
printed and retried at the next interval, and no failure record is
created before it succeeds. The watch checks the bound of 1,048,576
objects on that first listing. A running watch keeps creating records
after the prefix holds that many, and each later start then exits 2
until the prefix holds at most 1,048,576 objects. To recover, stop the
unit and delete objects under `events/failure-`; the next start records
and announces again each deleted identity that a report still lists.

One cycle runs these steps in order:

1. List `roots/`, then read every host record after the roots, as
   `report` does. Each root whose cache entry matches the listing is
   folded from the cache; every other root is read in the report's order,
   `status.json` first.
2. Fold the report document, with no `--build`.
3. Replace `reports/latest.json` with one put.
4. When at least one alert opened, store one host event. Once the event
   is stored, or when none is due, save the open alerts in the state
   directory. A failed event put ends the cycle after saving the alerts
   that were open and are still shown, so the closures it saw stay saved
   and the alerts that opened stay due.
5. Create up to 16 failure records, lowest id first.
6. Create the summary of the current UTC day when the watch has yet to
   see it stored.

A cycle that fails on a bucket call prints the error, stores nothing
further and runs again at the next interval. The next cycle that
succeeds derives its writes from its own document and day: each alert it
shows that is not in the watch's open set, each identity it lists that is not
known, and that day's summary. Each bucket call ends by the store's
waits, and a cycle has no deadline of its own. Every event is a
create-once put. A failure record or summary put that finds its object
present counts as stored. A host event put that finds its object present
counts as stored only when the object holds this event's bytes; another
event at that second fails the cycle, and a later second stores the
alerts. The watch's bucket writes are puts under `reports/` and
`events/`. The publisher and the sweeping hosts read only the prefixes
the Access table lists for them, so admission, credit and `campaign`
state directories stay independent of the watch. The clock reading taken
at the start of a cycle judges the document's host section, the alerts
and the summary's day; each root is judged at its own reading, as
[the cache](#the-cache) states.

The stored `seconds` covers the cycle from its start to just before the
report put. The printed `seconds` also covers that put and steps 4 to 6:
at most one host event, 16 failure records and one summary. The next
report stores that whole figure as `previous_seconds`; a failed cycle
leaves it as it was. A check of cycle length against the interval reads
the printed `seconds`, or `previous_seconds` when it reads the bucket
alone, which lags the last completed cycle by one report.

### The cache

The cache lives under `cache/` in the state directory and holds root
objects only; host records are read on every cycle, and `report` reads
every object. For each root an entry holds the objects the listing
showed, with their lengths and ETags, and what the report's read of that
root produced. A root is folded from its entry only when the listing
shows the same objects with the same lengths and ETags, every object
with an ETag. A read from the bucket conditions the download of each
object listed with bytes and an ETag on that ETag; a download that finds
the object replaced reads it again with no condition, as `report` does.
An object listed without an ETag, and one listed absent or empty that
holds bytes when asked, is downloaded with no condition. The read enters
the cache only when every call agreed with the listing: each download
matched its listed ETag, no object was gone at its download, and each
object the listing showed absent or empty was still so when asked. An
entry is one file replaced by
a staged write and a rename. Its first line is the SHA-256 of the rest of
the file, the header and the body, and every read checks it, so a cycle
folds a whole entry or none. An entry of another format reads as a miss.
Each cycle starts by removing the files under `cache/` whose names start
with a dot, the staged writes a kill left, and removes every file of a
root the listing no longer shows; a directory under `cache/` stays in
place and is printed. A `cache/` that is a symlink or no directory is
refused for lookups, writes and removals, and a symlinked entry is a
miss. The reserve is 2 GiB and 2 bytes free on the state filesystem,
twice the suspect list's download bound, so the cycle's downloads and
staged puts keep room; a stored report larger than about 1 GiB is
outside that reserve. The cache writes an entry only when the free space
holds the entry's bytes and twice the reserve, 4 GiB and 4 bytes, so a
cache that fills the filesystem stops one reserve above the level that
removes it. A state filesystem with less free space than that stores no
entry: each refused entry prints one line, and its root is read from the
bucket on every cycle. A refusal also removes the entry the root already
had, which the lookup read as a miss, and its bytes become free space for
later entries. `--cache-reserve BYTES` sets another reserve in place of
the 2 GiB and 2 bytes, and an entry then needs its bytes and twice that
many free. The watch's unit passes no `--cache-reserve`, so the watch
host keeps the default: a smaller reserve leaves the cycle's downloads
and staged puts less room than their bounds take. The flag exists for
the host tests, whose cases set a reserve that their own file system
holds or lacks. Each cycle
removes the `scratch/` an earlier cycle left and lists `roots/`; once
the listing succeeds it reads the free space, and with less than the
reserve free it removes every entry before it creates `scratch/` and
reads a root. The files a killed cycle left in `scratch/` are unlinked
before that reading. A filesystem such as xfs returns an unlinked file's
blocks in the background, shortly after the unlink, and the listing call
gives it that time. The cache keeps its entries when those files alone
held the missing space and their blocks are back by the reading; when
the blocks are still held, the cycle removes the entries and reads every
root from the bucket. When an entry
cannot be read, the cycle reads
that root from the bucket; a failed entry write or removal is printed
and the cycle continues. A root read from the bucket is judged at the
clock reading taken right after its `status.json` download, as `report`
judges it, and a root from the cache at the reading taken when its entry
is folded. The cache holds no judgment that depends on time, so the
document equals one folded from a full read of the same bucket contents
at the same readings.

### Failure records

A failure identity is a profile and a suspect key, across builds, where
the key carries the identity its run reported. A key that ends in `: `
carries a class alone, as `out of memory: ` and `wall limit: ` do for a
run that a limit ended, and its identity also takes the build: each build
that lists such a key under a profile gets one record. A key that
`campaign` cut at its 256-byte bound and that ends in `: ` takes the
build the same way, and so does the key `other`, which counts the
suspects past a profile's 256 keys and names none of them: one record for
each build and profile, whatever failures stand behind it. A record is
`events/failure-<id>.json`, where `<id>` is the SHA-256 of the
profile, a zero byte and the key, followed for a key that takes the build by
a zero byte, the build's id and `: `, so that the hashed bytes of such a
key end in `: ` and those of every other key end otherwise; this derivation is part of the stored
contract, and a change to it announces again each identity that is still
listed and whose id it changes. The id of a key that ends in `: ` took the
build first, and that of the key `other` later; a
watch of an earlier binary derived the id of such a key from the profile
and the key alone. The records it stored stay in the
bucket under those ids, and a watch of this derivation stores one record
for each build whose roots list such a key, at most 16 records a cycle. The
record holds `format` (1), `id`, and the `build`, `profile`, `key`,
`count`, `roots` and `rerun` of the report group of the lowest build id
that lists the identity in the cycle that creates it. It names the build
by its SHA-256; [running it again](#run-a-stored-suspect-line-again)
reads the revision from the fetched archive.

### Host events

An alert is an instance and a flag: a host state of `unhealthy`, `silent`
or `missing`, or `alarm` for a host in one of those states whose `reasons`
name its current root's alarm. The second opens also where the state
already stood for another cause, as behind an earlier root that is held.
An alert opens in the first cycle whose document shows it and closes
in the first that omits it. `events/hosts-<unix seconds>.json` holds
`format`, `written` and `alerts`, each alert that opened in the cycle with
its `flag`, `instance` and the host row's `reasons`, so an event names
the record's reason or error for a paused phase, a confirmation outcome
and each recorded error. The watch holds the
open alerts in memory and saves them in `alerts.json` once the event is
stored, or when none is due; it reads `alerts.json` at its first
decision after a start. A missing, unreadable or symlinked `alerts.json`
reads as no open alerts, so a lost `alerts.json`, or a watch killed
between the event and the save, stores the alerts still shown once more
after the next start. A save that fails is printed, and the watch then
attempts to unlink the file or symlink at `alerts.json` and sync the
state directory, so a restart stores the alerts still shown once more
instead of trusting an older set; the running watch keeps its open set
and repeats no alert. When that removal fails too, its error is printed
and `alerts.json` can still hold an older set: stop the watch, inspect
the entry and remove it before the next start. `alerts.json` also holds
the second of the last host event stored; a cycle whose clock reads no
later second, as after the clock stepped back, keeps its alerts due
until a later second, so its event key is never one an earlier event
of the saved state took. A put whose call fails after the bucket stored its event, as at a
lost reply or a stop, leaves the alerts unsaved, so a later cycle stores
them again under its own second. An alert still shown in the next cycle
is therefore stored at least once. An alarmed current
root reaches a person through the `alarm` alert of its host, whose reasons
name it. A host that turns unhealthy by the alarm lists both alerts in one
event where neither was open. Another critical reason that joins a
standing one opens no alert,
and neither does a new cause of an alarm that already stands: the
report shows both.

### The daily summary

`events/digest-<yyyy-mm-dd>.json` holds `format`, `day`, `written`,
`host_counts`, `builds` (each build's totals from the document,
`unconfirmed` and `commit` among them, without
its `failures`, `findings` and `unkeyed` lists), `failure_identities` (the
count of known identities) and `flags` (the document's flag count by
kind, `blocker` and `unresolved` among the kinds). Every UTC day with a successful cycle has one summary; a restart
on that day finds it present and creates no second one. One watch runs,
so a stopped watch stops the summaries, and a missing summary shows it.

### The watch's state directory

| Path under the watch's `--state` | Holds |
| --- | --- |
| `watch.lock` | the lock one watch holds while it runs |
| `alerts.json` | `{"format": 1, "open": [{"flag", "instance"}], "event"}`: the open alerts and the second of the last host event stored |
| `cache/<sha256 of the campaign>` | one root's cache entry |
| `scratch/` | one cycle's downloads and staged puts |

## State layout

| Path under `--state` | Written by | Holds |
| --- | --- | --- |
| `runner.lock` | runner | the lock one runner holds while it runs |
| `state.json` | runner | `format`, the stored assignment's SHA-256, the current root, and every root this runner created with its name, instance id, nonce, build, counts, confirm slots, stints, failures, CPU sums, alarm, confirmation, `pending` (admitted jobs not yet dispatched), `retry` (a failed sweep's boot id and boot-clock deadline) and `deleting` |
| `assignments/<sha256>.json` | runner | each stored copy of the assignment, with its commit record |
| `health.json` | runner | the health record |
| `logs/sweep.out`, `logs/sweep.err`, `logs/confirm.out`, `logs/confirm.err` | runner | the last child's standard output and error |
| `builds/<build>/archive`, `builds/<build>/campaign`, `builds/<build>/record.json` | runner | a fetched build and its commit record |
| `builds/.fetch-<build>/` | runner | a fetch in progress |
| `uploads/<campaign>/` | runner | the local copy of each of a root's three objects, and `receipt`, the digest of the snapshot whose upload of all three completed |
| `store/` | runner | downloads of `assignment.json` and `current.json` in progress, and the staged copy of the health record an upload reads |
| `probe/` | runner, `campaign` | the artifact directory of a running [profile probe](#the-profile-probe), removed when the probe ends and before the next one starts |
| `roots/<campaign>/` | `campaign` | a sweep root and its `confirm/state` |

The runner replaces `state.json`, each assignment copy, `health.json`
and the local copies by a staged write, sync, rename and parent sync, and
refuses a `state.json` that would pass its 16 MiB read bound. A loaded
`state.json` must name each root by its campaign name, with a valid name,
instance id, nonce and build, and its current root among them, or the
runner does not start. A `state.json` that belongs to another user, or
that its group or other users can write, is refused by its path, by the
runner at its start and by `retire`; the runner's own staged write
gives the file mode 0600. A link at `state.json`, or at a build's
`record.json`, is refused as well, whether or not its target stands. A root recorded without `deleting` loads as
not marked. It writes inside a root only through `campaign`.
The state directory and its `roots`, `logs`, `builds`, `assignments` and
`uploads` directories must belong to `sim` and be writable by no group or
other user, and every existing directory above the state directory must
be a real directory owned by root or `sim` and writable by no group or
other user unless it is sticky. These checks run at start; they constrain
other users, not root or `sim`.

## Health and `status`

`health.json` holds `format`, `written` (Unix seconds), `instance`,
`build`, `root`, `assignment` (the digest), `assignment_error`,
`upload_error`, `fetch_error`, `cleanup_error`, `stint` (the root's stint
count), `stint_seconds`, `phase`, `reason`, `sweep_overdue`, `exits`
(each child's last exit code, 128 plus the signal for a signalled child),
`alarm`, `confirmation` (`idle`, `running`, `backlog`, `held` or
`failed`), `confirmation_reason`, `confirming` (the root whose `confirm`
runs), `confirm_exit_root` (the root of `exits.confirm`), `held_roots`
and `held_root_names` (earlier roots of this instance whose confirmation
is held, at most eight names), `share_stint`, `stint_cpu_usec` and
`stint_capacity_usec`, and the root's running sums `cpu_usec` and
`capacity_usec`. Reasons and errors are cut to 4096 bytes. The phase is
`starting`, `sweeping`, `waiting`, `held`, `full`, `blocked` or
`stopped`. `alarm` and `confirmation` describe the current root. Of an
earlier root the record carries a held confirmation, in `held_roots`. An
earlier root's `failed` or `backlog` confirmation stays in `state.json`,
and its `alarm` in `state.json` and in that root's own totals.

The runner stores the record at `hosts/<instance-id>/health.json`, byte
for byte as the local file holds it, and writes the local record just
before each upload reads it, so the stored `written` is the upload's
start. An upload starts only after that write succeeds: a failed write is
printed to the runner's standard error and retried at each poll, and the
upload starts at the first poll whose write succeeds. Until a stop is
requested, an upload starts at least every half stint length and at least
every 300 seconds, in every phase, paused phases included, while the
runner's 100-millisecond poll runs, the previous upload has ended and the
local record can be written; a snapshot observation, which can take up to
60 seconds, holds the poll. The stored record's age can pass that period
by the time one put takes. With no assignment in force the stint length is
60 seconds.
A change of the stint length in force starts an upload at the next poll,
and until an upload stores the new length, uploads follow the shorter of
it and the length the stored record states, so the stored record states
the stint length that judges its age. Each upload runs on its own thread,
one at a time, so a failing or hung put delays no stint, and the store's
120-second wait or a stop signal ends it. A failed read or upload of the
record is named under `upload_error`, ahead of any store pass error, until
an upload of the record succeeds or a stop begins; a store pass that
succeeds leaves that error in place, and an error polled after the stop
signal leaves the earlier one. The stop clears it before it writes the
`stopped` record, and a failed final put names its own error. The upload
that succeeds after a failure is followed by another at the next poll,
which stores a record that no longer names the failure. At a stop the
record with phase `stopped` is the last one stored, after the final
snapshot upload. A stop whose local write of the `stopped` record fails
makes no final put, so the last stored record stays. The `stopped`
record of a planned stop holds a `reason` of `null`, and that of a
runner that ends on an error holds the error. A record written between
the stop's start and the `stopped` record, as the one a stopped
`confirm` writes when it ends, keeps the phase and the reason the
runner had when the stop began, in a planned stop and in an error stop
alike.

`sweep_overdue` is true while the running sweep has lasted longer than
the assignment's `stint` plus its `wall` plus 300 seconds on the runner's
monotonic clock, and false otherwise; the runner computes it at each
write of the record. The record of a runner that cannot start holds
`null` there. A sweep ends its stint after `stint` seconds, each worker
then finishes a run of at most `wall` seconds, and the 300 seconds are the
allowance for the sweep's other work: its two archive verifications, its
reads of the worker's listing and rule catalog, its workers' exit wait
and its last write of `sweep.json`. The runner keeps waiting for an
overdue sweep and keeps replacing the health record, so the record stays
fresh and marks the current root's sweep overdue.

A stint's CPU share is the change in `usage_usec` of `campaign/sweep/`
over the stint, divided by online CPUs times the stint's wall time:
`stint_cpu_usec / stint_capacity_usec`, measured in stint `share_stint`
of the current root. The share includes worker start-up and the sweep
controller. A group that does not exist before the sweep starts counts
from 0. A counter that cannot be read, or reads lower after the stint
than before, leaves the stint unmeasured: its fields are absent and the
root's sums skip it. A failed sweep adds to the sums and publishes no
stint share. The root's share is `cpu_usec / capacity_usec` over the
stints whose exit the runner recorded; a stint that a kill of the runner
interrupted is in neither sum.

Each worker has one CPU, so the workers' part of a stint's share is at
most `workers / online CPUs`, and the sweep controller's CPU time adds to
it. With the unit's 1 confirm slot and 0 system cores a host has
`online CPUs - 2` workers: on 32 CPUs the 30 workers bound their part at
0.9375. With the command-line defaults of 8 confirm slots and 4 system
cores a host has `online CPUs - 13` workers: on 96 CPUs the 83 workers
bound their part at about 0.865, and it reaches 0.9 from 130 online CPUs. `check` accepts a
partition below that, and `status` then exits 1 for each measured stint
below 0.9 while the host sweeps at its partition's limit.

`sim-host status --state DIR` prints the record with `share`,
`root_share`, `stale`, `age`, `verdict` and `reasons` added. `age` is the
whole seconds from the record's `written` to the second `status` read
its clock at, behind its read of the record, so a stale record states for
how long the runner has
written none; it prints `unknown` for a record with no `written` or one
written ahead of that clock. A reason whose
cause the record holds as a text ends with `: ` and that text: `phase`
and a critical phase's name with the record's `reason`, `confirmation`
and an outcome other than `idle` or `running` with its
`confirmation_reason`, and `assignment error`, `upload error`,
`fetch error` and `cleanup error` each with that error. A text longer than
256 bytes is quoted up to 256 bytes, followed by `(cut from N bytes)` with
its whole length. `report` and the watch's host events copy these
reasons. A missing field
prints `unknown`; an error field with no error prints `null`. With no readable record it prints only `error` and
`verdict: unknown`. The `error` names the path it read: `no health record:`
with the record's path where the state directory holds none, `no health
record: the state directory <DIR> does not exist` where nothing stands at
`--state`, as at a mistyped path, and the record's path ahead of the
cause where the record does not open, is no regular file, holds more
than 1 MiB or does not parse.

| Exit | When |
| --- | --- |
| 2 | `format` is not 1, `alarm` is set, `sweep_overdue` is set, the phase is `waiting`, `held`, `full`, `blocked`, `stopped`, missing or unrecognized, confirmation is `held` or an unrecognized value, a record that names a root lacks `alarm` or `confirmation`, `held_roots` is above 0, the record is older than two stint lengths, its age is unknown or in the future, or its stint length is outside 1 to 4294967295, or no record reads |
| 1 | confirmation is `backlog` or `failed`, the stint's `stint_cpu_usec` is less than nine tenths of its `stint_capacity_usec`, or an assignment, upload, fetch or cleanup error is recorded |
| 0 | otherwise |

Where standard output refuses the record, `status` writes
`sim-host status: standard output: <error>` on standard error. A verdict
of 1 or 2 keeps its exit, and a verdict of 0 exits 3, so no caller reads
success beside a record it did not get.

## `check`

`sim-host check --bucket NAME [--cgroup DIR] [--confirm-slots N] [--system-cores N] [--system-memory BYTES]`
takes a `--cgroup` that is an absolute path without `..` and that passes
through no symlink, as `run` does, and
reads only `assignment.json` from the bucket, into a new private
directory under the temporary directory that it removes, prints the
partition, and exits 2 when any of these holds, 0 otherwise:

- the host has no instance id;
- the worker count is not 1 to 1024;
- the process's CPU affinity holds fewer CPUs than are online, which the
  partition takes in full;
- the workers' memory, 2 GiB for each confirm slot, 2 GiB for
  confirmation's one triage slot, and `--system-memory` (default 4 GiB)
  for the system, the runner and the controllers pass `MemTotal`;
- the unit's cgroup lacks a delegated `cpu`, `memory` or `pids`
  controller, or this user may not write the unit's cgroup, its
  `cgroup.procs` or its `cgroup.subtree_control`;
- the unit's cgroup or an ancestor sets `cpu.max` or `memory.max`.

The unit keeps the `--system-memory` default; the
[measured partition](#measured-partition) records no system memory
figure. `check` exits 2 as well when the assignment, the cgroup, the
affinity mask or `MemTotal` cannot be read, and when standard output
refuses the partition, with `sim-host check: standard output: <error>` on
standard error.

`check` bounds the assignment's `memory` from 1 byte upward, the bound
every read of the document holds it to, and from above by the sum it
compares with `MemTotal`. It checks no floor a worker needs: `check`
passes a `memory` below a worker's measured peak, and a worker that then
needs more than its limit can be killed on the host, which the sweep
lists as a suspect of class `out of memory`. The
[measured partition](#measured-partition) says how its `memory` was
chosen from a worker's measured peak.

`check` asks no build either: a profile or a count that the build cannot
sweep passes it. The [profile probe](#the-profile-probe) of each host
refuses the copy, as far as the build's launcher can answer.

## Fuzz host

A fuzz host runs `campaign fuzz` on the archived worker's `campaign`
fuzz target around the clock, as
[the supervisor README](../../crates/campaign-supervisor/README.md#fuzz-the-archived-worker)
describes the command. It is one dedicated host outside the sweeping host
set. It is an aarch64 instance with Neoverse V2 cores, the production
architecture, on an aarch64 machine image of its own, and it runs only
the archive it builds: an archive pins the host's program interpreter by
digest. Of the [host contract](#host-contract) it meets the kernel,
cgroup-v2, systemd and filesystem items. It reads no instance id and
reads and writes no bucket object, so it needs no `aws` CLI and no role.
Its findings stay on the host and are lost with it, which is accepted
while an operator reads `fuzz-status` daily.

Prepare the host once, as root unless a step says otherwise:

1. Create the user and its directories on the xfs or ext4 mount. Every
   path below holds only the bytes `A-Za-z0-9/._=,-`, because libFuzzer
   passes the root and archive paths to a shell when it merges the
   corpus, and `campaign fuzz` refuses another byte. Give a separate
   data volume an `/etc/fstab` entry or a mount unit; `nofail` serves.
   The unit waits for the mounts of `/data/fuzz` that systemd has a unit
   for:

   ```sh
   useradd --system --create-home fuzz
   install -d -o fuzz -g fuzz -m 0700 /data/fuzz /data/fuzz-src
   ```

2. Build and install the pinned native SPDK under `/usr/local`; the
   worker links it. The archive build accepts only an install whose
   header digest equals the one in
   `crates/spdk-sys/src/generated/installs/aarch64-unknown-linux-gnu-neoverse-v2`,
   which was taken from an install configured with
   `--prefix=/usr/local`. The installed `rte_build_config.h` holds the
   prefix, and the build takes the digest with the install's prefix
   replaced by the record's. An install of the same headers under
   another prefix therefore has the record's digest and passes that
   check. An install stands under a path of plain ASCII that holds no
   space: the build reads each answer of `pkg-config` in the one closed
   form that `crates/kestrike-tools/src/tools/native_install/reader.rs`
   states as a table, words
   of the bytes `0x21` to `0x7E` without the backslash, and refuses an
   install whose metadata prints another byte by a line that names the
   query and the row. SPDK's libraries name the tree the install was
   built in, so the `TMPDIR` of `install.sh build` is held to the same
   form, and `build` itself ends ahead of its clone where the build
   tree's path, as spelled or as resolved, holds a byte outside
   `A-Za-z0-9/._+-`, bytes that lie inside that form. The digest is
   the SHA-256 of the stream of each header's name, a NUL byte and the
   header's bytes, and the build claims no more of an install's headers
   than that their stream is the record's. Where an install's digest is
   another,
   step 3's archive build fails and names that digest and the
   record. `native/install.sh build` takes only a prefix that is absent
   or empty, which `/usr/local` is not, so build from the SPDK tree as
   "Prerequisite install" in `crates/spdk-sys/src/lib.rs` states for a
   manual build: the three submodules, each patch of
   `crates/spdk-sys/native/patches/`, then the `configure`, `make` and
   `make install` commands, at the SPDK and DPDK commits that section
   names. Each build of the install starts from a fresh clone of the
   SPDK tree with its three submodules checked out anew: a tree that an
   earlier build patched still holds that build's patches. Step 3 sets no
   `SPDK_PKG_CONFIG_PATH`, and with the variable unset the archive build
   reads `/usr/local/lib/pkgconfig`.

   The install holds the patch set of one revision, and every archive
   the host builds links it. The archive build checks eight of the
   twelve patches by the symbols or the code of the install's archives,
   as the documentation of `crates/spdk-sys` lists, and reads one symbol
   for each of the other four, `0008` to `0011`. Over an install that
   lacks one of the four, a release build stops and a debug build goes on
   with one warning. The archive build is a debug build. So it links an
   install built from another text of a patch that passes those checks and
   reports nothing, and one built from a set without one of the four with
   that warning. A start that attaches an ENA port over a driver
   without a mark notes one line for each mark the driver lacks: the
   program `kestrike-client` writes it, and a linked `start` and the C
   interface's start write none of it
   ([the hosted client's guide](hosted-client.md#the-native-libraries-log-lines)).
   Take the patches from a
   clean checkout of the revision the first archive is built at, and
   keep that revision's commit id with the host's records as the
   install's once `make install` has exited 0. A later build of the
   install deletes the kept id ahead of `make install`, its first write
   under `/usr/local`, and keeps the id of the revision whose patches it
   applied once `make install` has exited 0. A host that holds no commit
   id for its install builds and installs the native SPDK again ahead of
   its next archive build. Step 3 compares the patch set of the revision
   it checks out with the install's.
3. As `fuzz`, install the pinned stable and nightly Rust toolchains,
   check out the revision to fuzz into `/data/fuzz-src` and leave it
   clean. Then compare its patch set with the install's, and build
   `campaign` and the instrumented archive.

   When following [the verified branch](ci.md#the-verified-branch),
   fetch the commit, check its gate record against the publication log
   and pin the checked commit before building. A missing or mismatched
   record stops the update. Use that commit for both builds.

   Before each archive build, run the comparison below, with the commit id kept in step 2
   in place of `BUILT`. Exit status 0 means that the checked-out
   revision holds the install's patches. On exit status 1, or where the
   host holds no commit id for its install, build and install the native
   SPDK again as step 2 states, with the patches of the checked-out
   revision, ahead of the archive build. Any other exit status means
   that Git could not compare the two revisions, and stops the build: no
   archive is built until the comparison has exited 0. The comparison
   reads the two revisions and no file of the checkout. It holds for a
   clean checkout, whose patch directory holds its tracked files alone,
   and for patches tracked as regular files: a manual build applies each
   patch file of the directory, an untracked one among them, and Git
   compares a tracked link by its text, not by the file it leads to.

   ```sh
   git -C /data/fuzz-src diff --quiet BUILT HEAD -- crates/spdk-sys/native/patches
   ```

   The archive build takes the flags that `campaign_fuzz` in
   `scripts/rust-lane.sh` gives the worker on an aarch64 host:
   AddressSanitizer with coverage counters, and two of the architecture.
   `-C target-feature=+lse` compiles atomic operations to the LSE
   instructions of the host's cores. `-Clink-arg=-Wl,-z,start-stop-gc`
   lets GNU `ld` drop libFuzzer's unused entry point; a link that keeps
   it fails on the undefined `rust_fuzzer_test_input`. `RUSTFLAGS`
   replaces the flags a Cargo configuration file sets, so every flag is
   named here. Compare the flags with the lane script before each build:

   ```sh
   # as fuzz, in /data/fuzz-src
   STABLE=$(sed -n 's/^ *STABLE: "\(.*\)"$/\1/p' \
     .github/workflows/agent-checks.yml)
   NIGHTLY=$(sed -n 's/^ *NIGHTLY: "\(.*\)"$/\1/p' \
     .github/workflows/agent-checks.yml)
   RUSTUP_TOOLCHAIN="${STABLE:?}" cargo build --locked --release -p campaign-supervisor
   FLAGS="-Zsanitizer=address -Cpasses=sancov-module"
   FLAGS="$FLAGS -Cllvm-args=-sanitizer-coverage-level=4"
   FLAGS="$FLAGS -Cllvm-args=-sanitizer-coverage-inline-8bit-counters"
   FLAGS="$FLAGS -Cllvm-args=-sanitizer-coverage-pc-table"
   FLAGS="$FLAGS -Cllvm-args=-sanitizer-coverage-trace-compares"
   FLAGS="$FLAGS -Cdebug-assertions -C target-feature=+lse"
   FLAGS="$FLAGS -Clink-arg=-Wl,-z,start-stop-gc"
   RUSTUP_TOOLCHAIN="${NIGHTLY:?}" CARGO_PROFILE_DEV_OPT_LEVEL=3 \
     RUSTFLAGS="$FLAGS" \
     target/release/campaign sim archive --output /data/fuzz/archive
   # as root
   install -m 0755 /data/fuzz-src/target/release/campaign /usr/local/bin/
   ```

   `STABLE` and `NIGHTLY` are the workflow's pins at the checked-out
   revision, the toolchains to install: the block builds `campaign` with
   the first and the archive with the second. With no target set the
   archive build binds the host's own triple,
   `aarch64-unknown-linux-gnu`. `sim archive` exits 0 once the archive
   is written and verified.

   As root, install the pinned LLVM's `llvm-symbolizer`, the `LLVM`
   version of `.github/workflows/agent-checks.yml` at the checked-out
   revision, in a directory of the unit's `PATH`, such as
   `/usr/local/bin`. The worker's sanitizer names the frames of a report
   through it, and `campaign fuzz` keys a crash, a timeout or a leak that
   left no claim by its report's first named function outside the runtimes, as
   [the key table](../../crates/campaign-supervisor/README.md#findings)
   states. With no `llvm-symbolizer` on that path every frame is
   unnamed, and each such failure keeps its kind key, `libfuzzer: crash`,
   `libfuzzer: timeout` or `libfuzzer: leak`. `llvm-symbolizer --version` prints the
   installed version.
4. Install the unit and read back what systemd loaded:

   ```sh
   install -m 0644 /data/fuzz-src/crates/sim-host/campaign-fuzz.service \
     /etc/systemd/system/
   systemctl daemon-reload
   systemctl show campaign-fuzz.service -p Restart -p RestartUSec \
     -p RestartPreventExitStatus -p RequiresMountsFor -p TimeoutStopUSec
   ```

   The readback shows `on-success`, 30 seconds, the four signals,
   `/data/fuzz` and a stop timeout above the supervisor's 180 seconds
   of grace. It shows the loaded values and exercises none of them.
5. Run three one-hour runs, as root, one after another on the root,
   before the unit's first start on an archive whose nightly or
   `libfuzzer-sys` has no such runs on the host. One run holds the root,
   so `campaign-fuzz.service` stays stopped through them. Each takes the
   installed unit's shell line with `--for 3600` and runs it in a
   transient unit with the unit's user, mount, delegation and stop
   settings:

   ```sh
   LINE=$(sed -n "/^ExecStart=/{s|^ExecStart=/bin/sh -c '\(.*\)'\$|\1|
     s|--for [0-9]* |--for 3600 |p}" /etc/systemd/system/campaign-fuzz.service)
   [ -n "$LINE" ] && systemd-run --wait --collect --unit campaign-fuzz-hour \
     --uid fuzz --gid fuzz -p RequiresMountsFor=/data/fuzz \
     -p 'Delegate=cpu memory pids' -p KillMode=mixed \
     -p TimeoutStopSec=300 -p LimitNOFILE=65536 -p TasksMax=infinity \
     /bin/sh -c "$LINE"
   ```

   `systemd-run` exits with the command's code. The run's number `N` is
   `next` in the `fuzz-status` read before it. On a root that holds no
   fuzz run, that read exits 2 with `the root holds no fuzz run`, and
   `N` is 0. From a second shell, read worker 0's last `ft` three times
   while the run goes: once `runs/N/w0.stderr` is 2 minutes old and
   holds libFuzzer's `INITED` line, which ends its load of a kept
   corpus, again when the file is 20 minutes old, and again near the
   run's end:

   ```sh
   grep -o ' ft: [0-9]*' /data/fuzz/root/runs/N/w0.stderr | tail -n 1
   ```

   The runs pass when each exits 0, its `run.json` holds `ending`
   `deadline`, and its last `ft` is above its first. Repeat a run whose
   worker 0 failed, since its replacement writes another file. Keep the
   nine values with the nightly and the `libfuzzer-sys` version they
   belong to.
6. Start the unit once by hand:

   ```sh
   campaign fuzz-status --root /data/fuzz/root
   systemctl start campaign-fuzz.service
   ```

   Enable the unit, with `systemctl enable campaign-fuzz.service`, only
   after one run started by it ended with exit 0, caught its control and
   adopted its merge. The run's number `N` is `next` in the
   `fuzz-status` read before the start, and 0 on a root that holds no
   fuzz run, as in step 5. The run passed when `runs/N/run.json`
   holds `ending` `deadline`, `archive` null and `merge.adopted` true and
   the unit then starts run `N+1`: `deadline` is the ending of a run
   whose control was caught, and the unit starts a next run 30 seconds
   after an exit 0 alone. The merge's time is measured on one-hour runs,
   and this check is the first four-hour corpus under its bound. Enable
   the unit only for the pinned nightly and `libfuzzer-sys` whose three
   one-hour runs on the host, the first measured runs or step 5's,
   showed libFuzzer's `ft` still rising after 120 seconds. A change of
   the workflow's `NIGHTLY` or of `libfuzzer-sys` in
   `crates/kestrike/Cargo.toml` repeats step 5 before the unit starts
   on the new archive.

`crates/sim-host/campaign-fuzz.service` runs
`campaign fuzz --root /data/fuzz/root --archive /data/fuzz/archive --for
14400 --workers 8` as `fuzz`, once `/data/fuzz` is mounted.
`Delegate=cpu memory pids` hands the unit's cgroup to the command.
Controllers are enabled for a cgroup's children only while the cgroup
itself holds no process, and the command takes a cgroup root of its own,
so the unit's shell line moves itself into a `command/` child, enables
the three controllers for the unit cgroup's children and passes the
sibling `campaign/` as `--cgroup-root`. `KillMode=mixed` sends the stop
signal to the command alone, which passes it to its workers and adopts no
merge. A stopped run that closes without error exits 0; a control
already missed still exits 1, and a failed closing check or write exits
4. The command kills a worker that still runs 180 seconds after the
stop, and `TimeoutStopSec=300` is the budget for that grace and the
closing writes; a longer grace in the supervisor moves the unit's value
with it. `Restart=on-success` with
`RestartPreventExitStatus=` starts the next run 30 seconds after an exit
0 and after no other end: a missed control (1), a refusal (2), a busy
root (3), a held record (4) and a death by signal stop the unit and stay
visible in `systemctl status`. The shell line itself fails with 1 or 2
when a cgroup write fails; such an exit leaves no new `runs/N/`, and
`journalctl -u campaign-fuzz` holds its message. After an exit 1 of the
command, `alarm` stays set in that root: explain the miss first, then
start a new root with the old corpus, as for a root that counts the key
`other` below.
Every later start on that root, a boot's included, exits 4 and leaves
`control/`, which holds the missed control's files, as that run stored
it.

A new archive links the install of step 2: before it is built, run
step 3's comparison in the clean checkout of the new revision. On exit
status 1, or where the host holds no commit id for its install, build
and install the native SPDK again with that checkout's patches; any
other exit status but 0 stops the build, as step 3 states.
To follow [the verified branch](ci.md#the-verified-branch), first check
and pin its commit as in step 3. Leave the running unit alone if that
check fails. Then stop the unit, build a new archive at a new path and
reinstall `campaign` from the same checkout, rename `/data/fuzz/archive`
to a path named for its build digest and put the new one in its place.
Compare the installed unit with that revision's
`crates/sim-host/campaign-fuzz.service`, carry the host's own values,
such as `--workers`, into the new unit, run `systemctl daemon-reload`
and read the unit back as in step 4. When the new revision changes the
workflow's `NIGHTLY` or `libfuzzer-sys` in
`crates/kestrike/Cargo.toml`, repeat step 5's three one-hour runs
before the start. Take `N` from `next` in `fuzz-status`, then start the
unit; the corpus carries over. Keep each old archive until the findings
of its build are triaged, since a finding reruns on the archive that
`record.json` names. The new archive passed when `runs/N/run.json`
holds a `build` equal to the SHA-256 of the new archive's `build` file,
`ending` `deadline`, `archive` null and `merge.adopted` true.

Size the workers by cores, memory and the state volume. Each worker runs
in a cgroup with a ceiling of one CPU and `--memory` bytes, 8 GiB by
default, so keep the worker count at or below the host's cores and the
workers' summed limits below the host's memory: 8 workers take 64 GiB of
limit. `campaign fuzz` checks that sum against the cgroup limits above
its root alone, and the unit sets none. The first runs on an
r8gb.4xlarge instance (16 Neoverse V2 cores, 128 GiB nominal, 123 GiB
reported) measured 8 workers of the AddressSanitizer build, and the
largest pen peak over three one-hour runs was 718 MiB, so the unit
keeps that count and the default limit. More workers add corpus files,
and one worker with one CPU merges them within 1,800 seconds, so the
first run at another count passes step 6's merge check before the
count stays. A root keeps 16 run directories, and more only where its
`fuzz.json` was lost or is older than they are, and the command kills a worker or a merge whose output file it finds
past 64 MiB. It reads the sizes every 100 ms, so a file can end larger
than that. A run starts at most 15 replacement workers, each with an
output file of its own, so budget `N + 16` GiB of run output for a root
with `N` workers. Keep free space above that budget for the corpus, a
merge's second copy of it, each kept run's merge control file, 1.2 MB
in the first runs and larger with the corpus, the failure directories,
each with a rerun's output under the same threshold, and every retired
root, hand merge directory and old archive.
The three first runs of one hour with 8 workers left a root of 9 MB.

Read the root every day, and keep each day's output to compare with the
next:

```sh
campaign fuzz-status --root /data/fuzz/root
systemctl status campaign-fuzz.service
df -h /data/fuzz
```

`alarm`, a rise in `control.missed`, a new key or a risen count in
`keys`, a `failed_merges` above 0, a `run.json` written since the last
read whose `ending` is other than `deadline` or whose `merge.adopted` is
other than true, and a unit that is not running each need a look. The
newest `runs/N/` of a running unit holds no `run.json` yet. `runs` in
`fuzz-status` gives each kept run's `ended`, `ending`, `merge` and the
keys its workers failed under, so one read shows each run that ended
since the last read and is among the last 16 below `next`: a key whose
`rerun` is set there is new in that run, and a run that reads
`"record": "absent"` below the newest was killed or ended ahead of its
record. A run in flight at a read is numbered one below that read's
`next`. Where the oldest entry's `run` is at or above the last read's
`next`, the run that was in flight at that read is no longer kept and
its ending went unread. Where the oldest entry's `run` is above that
`next`, the runs numbered from that `next` up to that entry went unread
as well.

`runs_from_next` in the output, and a line with `unpruned` in
`journalctl -u campaign-fuzz` from the start, tell that `runs/` holds
directories numbered at or above `next`, as behind a lost or an older
`fuzz.json`. A start can take `next` between the two reads of one
command, so read again before you act on one. No start files what such a
directory holds. Each start whose number one of them holds ends with exit
4, which stops the unit. Once the number has passed them they take kept
places, up to all 15 below a run, and the root's newest runs are pruned in
their stead. So stop the unit, move those directories out of `runs/` and
keep them as records of their own, and start the unit again. A run whose
number `last.refused` names never ran: the entry of that number in `runs`
is the older directory's.

For a merge
left unadopted, `merge.cause` in `run.json` and `runs/N/merge.stderr`
give the cause. A run that 16 failed workers ended exits 0, so the unit
keeps restarting through such runs and only the counts and the ending
show them. Triage a new key as
[the simulation guide](simulation.md#triage-a-fuzz-finding) says. A root
that an earlier `campaign` wrote keeps its `libfuzzer: crash` key with
its count and directory, and a later crash whose report names a place is
a new key beside it. When
the unit has stopped, the command's last message in
`journalctl -u campaign-fuzz.service` names the cause: a root that holds
a failure past its keys, or whose planted control was missed, takes the
new root below, a corpus past the
files a run starts from takes the manual merge below, and
[the exit table](../../crates/campaign-supervisor/README.md#findings)
covers the rest. A death by signal and a failed mount dependency leave
no message of the command: `systemctl status` names the signal on its
main process line, and the journal holds systemd's `Dependency failed`
line. Save the status output before the next start replaces it.

A root whose `fuzz.json` counts the key `other`, which the first failure
past a full key table leaves, or whose `alarm` is set, exits 4 at every
start. A root that holds 256 keys and no `other` still starts. As root, stop
the unit with `systemctl disable --now campaign-fuzz.service`, so that
a boot starts no run on a root without its corpus. After the move,
start it with `systemctl start campaign-fuzz.service`, and enable it
again only when it was enabled before. Between the two, as `fuzz`,
start a new root with the old corpus and keep the old root as the
record, under a name that no earlier root has:

```sh
# as fuzz, with the unit stopped
cd /data/fuzz
OLD=root-$(date -u +%Y%m%dT%H%M%SZ)
mv -T root "$OLD" && mkdir -m 0700 root &&
  mv -T "$OLD/corpus" root/corpus && sync . root "$OLD"
```

The block ends with a sync of the three directories it changed, so
start the unit only after it exits 0. When the block stopped early,
finish it from the same `$OLD`: make `root` when it is absent, run the
last rename when `$OLD/corpus` still exists, then run the sync.

A run refuses a corpus past 65,536 files with exit 4, before the one step
that shrinks it. A merge that runs past 1,800 seconds is killed and
leaves the corpus as it was, and `merge.cause` in `run.json` names the
time bound. Merge either corpus by hand, as `fuzz`, with the unit
stopped and disabled as above, and start it as above after the
replacement. A hand merge has no time bound. The
merges of the first runs read 9 to 18 files a second, one to two hours
for 65,536 files at those rates, so run it in a session that outlives a
logout, such as `tmux`. Of the three limit flags, `-max_len` and
`-timeout` are `LIMITS` and `-rss_limit_mb` is `rss_limit_mb` of the
default `--memory`, in
`crates/campaign-supervisor/src/campaign/seeds/fuzz.rs` at the installed
revision; compare them first. A hand merge reads the corpus alone, and
the next run writes the worker's seeds again. Each attempt takes a
directory of its own, which holds its output, its artifacts, its control
file, its log, its exit status and the digest of the archive's build:

```sh
# as fuzz, with the unit stopped
cd /data/fuzz
M=merge-$(date -u +%Y%m%dT%H%M%SZ)
mkdir "$M" "$M/merged" "$M/artifacts" &&
  sha256sum < archive/build > "$M/build" &&
  { env -i LD_LIBRARY_PATH=/data/fuzz/archive/lib \
    /data/fuzz/archive/worker --fuzz campaign \
    --artifacts "/data/fuzz/$M/artifacts" -- -merge=1 \
    "-merge_control_file=/data/fuzz/$M/merge.txt" -max_len=65536 \
    -timeout=60 -rss_limit_mb=6144 \
    "-artifact_prefix=/data/fuzz/$M/artifacts/" \
    "/data/fuzz/$M/merged" /data/fuzz/root/corpus > "$M/log" 2>&1
    echo $? > "$M/status"; }
```

A merge exits 0 even when every inner process failed, and it prints its
success line before it writes `merged/`. Replace the corpus only when
the attempt's status is 0, its log holds the success line, and `merged/`
holds exactly the files the log counts, 1 to 65,536 regular files and no
other entry, each named by the SHA-1 of its bytes as libFuzzer names it.
The block counts the files whose whole name is the SHA-1 of their bytes,
so a file that it cannot read fails the check, and it moves nothing when
a check fails:

```sh
N=$(sed -n 's/^MERGE-OUTER: \([0-9]*\) new files.*/\1/p' "$M/log")
[ "$(cat "$M/status")" = 0 ] &&
  grep -q 'MERGE-OUTER: successful in' "$M/log" &&
  [ "$N" -ge 1 ] && [ "$N" -le 65536 ] &&
  [ "$(find "$M/merged" -mindepth 1 -maxdepth 1 -type f | wc -l)" = "$N" ] &&
  [ -z "$(find "$M/merged" -mindepth 1 ! -type f)" ] &&
  [ "$(cd "$M/merged" && find . -type f -exec sha1sum {} + |
    awk '$0 == $1 "  ./" $1' | wc -l)" = "$N" ] &&
  sync -f "$M/merged" &&
  mv -T root/corpus "$M/corpus-before" && mv -T "$M/merged" root/corpus &&
  sync root "$M"
```

As the run's own swap does, the block syncs the filesystem that holds
`merged/` before the first rename, so the merged files are durable
before a rename publishes them, and it syncs the two directories the
renames changed, `root` and `$M`, after the second. After either recovery
below, run `sync root "$M"` before restarting the unit. If the rename
already restored the corpus, run just the sync. Keep the unit stopped
until the sync succeeds.

When the first rename ran alone the root holds no corpus, and a start
of the unit makes a new one, which its workers fill. With the unit
stopped, `mv -T "$M/corpus-before" root/corpus` puts the corpus back
over an absent or empty `root/corpus`; move a `root/corpus` that holds
files to `$M/corpus-started` first. To undo a replacement, with the
unit stopped:

```sh
[ -d "$M/corpus-before" ] && [ ! -e "$M/merged-undone" ] &&
  mv -T root/corpus "$M/merged-undone" &&
  mv -T "$M/corpus-before" root/corpus && sync root "$M"
```

When the undo's first rename ran alone,
`mv -T "$M/merged-undone" root/corpus` puts the merged corpus back. An
undo after a run of the unit leaves that run's new inputs in
`merged-undone`. The undo lasts while `corpus-before` exists: keep it
until the first run of the unit that started after the replacement has
written a `run.json` with a `corpus.before` equal to `N`, which shows it
started from the merged corpus, and that run or a later one has written
a `run.json` with `ending` `deadline`. A later run starts from the
corpus the earlier runs changed, so only the first run's
`corpus.before` shows the merged corpus.

A file in `$M/artifacts` is an input that ended an inner process, and
the merge passed over it: `first-failure.*` holds the worker's record of
the first, and each file that libFuzzer wrote, such as a `crash-`,
`timeout-` or `oom-` file, is one such input. An attempt count above 1
in the success line is a reason to look there. Such a file is a failure
that no run of the unit files, so keep `$M` as its record and keep the
archive until it is triaged. Triage each input from step 2 of
[the simulation guide](simulation.md#triage-a-fuzz-finding) with these
in place of a failure directory: the input file for `input`,
`first-failure.claim` and `first-failure.bundle` for the first input's
`claim` and `bundle`, `log` for `stderr.tail`, and the digest alone,
`BUILD=$(cut -d' ' -f1 "$M/build")`, and an empty `INPUT=` for the two
values step 2 reads from `record.json`: `build` holds the digest followed
by two spaces and `-`, as `sha256sum` prints it, and no record holds a
digest of the input, so its copy is rerun unverified. A kept input has no key and no stored
rerun result. Remove `$M` once `corpus-before` is done with and
`artifacts` is empty or triaged.

## Tests

`cargo test -p sim-host` runs the unit tests and the `host` target, which
drives the `sim-host` binary against fake `campaign`, `aws`, `git` and
`cargo` binaries, the system `tar`, a directory in place of the bucket, a
loopback metadata service and a directory tree in place of the cgroup.
A watch case that counts cache entries or cache reads starts its watch
with `--cache-reserve 0`, so its result is the same on a host with
little free space; the case of the reserve's refusal reads the free
space of its state file system and passes a reserve above it.
The one-host run of the pinned image and the two-host check are the
end-to-end checks.

The unit tests make their scratch directories under `TMPDIR`, or `/tmp`
where it is unset, and the `host` target makes its cases' directories
under `tmp` of Cargo's target directory, `target/tmp` by default,
whatever `TMPDIR` reads, both by the rule `run` holds its state
directory to: `TMPDIR`, or that `tmp`, and each directory above it up to
`/` belongs to root or to the user who runs the tests, and its group or
others can write it only where it is sticky. Where a user namespace
shows root's directories under another user ID, as it can show `/home`
and `/tmp`, each unit test that makes a scratch directory under one of
them fails with `<directory> holds <scratch directory> and belongs to
another user`. Run the unit tests with `TMPDIR` set to a directory that
meets the rule; the `host` target needs a target directory that meets
it.
