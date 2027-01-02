# The gated owner on a cell

Read this before you run, or change, a case of `storage::device::spdk::hardware_tests::gated::commands` on a cell
of the network-disk kind (`ebs` in the code), or the gate file of an exercise that starts one. The cell's usage
text, which a gated case prints with each exit of 2, states the cell's own variables and records; this guide
states what the gated module adds. `prepare` prints its own inputs between its reason and that text.

Each exit of 2 that a gated case words, in this module or through the cell's commands, writes its reason as
the first line of the error stream, `cell: ` and the reason, ahead of the usage text, and ends the stream
with one line more, `cell: refused with 2: ` and the reason's first line. A reader of the stream's last line
meets the reason there.

A reason of the cell's reader of the `KESTRIKE_CELL_*` variables (`Reader` in `cell/inputs.rs`) names its
variable. For a variable that is unset where a case requires it, the reason reads as `KESTRIKE_CELL_RUN is not
set`. For a value that the reader's own rule refuses (the run's name, a whole number, an absolute path, the
device's node, the count of bytes, the limit), it reads the variable's name, the value and the rule the value
breaks, as `KESTRIKE_CELL_STATE: state: an absolute path`. A value that is not UTF-8 reads the same way, by
its lossy decoding and the rule `a value in UTF-8`. The reason prints at most 200 bytes of the value, with each
control character escaped, and a value it cut is followed by the count of the bytes printed and of the
value's bytes. A refusal that a case words itself keeps the case's words.

## What the cell must supply

A cell starts the gated cases `wipe`, `prepare`, `start`, `check` and, in a cycle of the exercise `replacement`,
`replace` with `env`, one `NAME=VALUE` word for each input,
the test executable of the `kestrike` library target, `--ignored`, `--exact`, the case's full name and
`--nocapture`. The
gated `start` runs the case `owner` as its transient unit. An executable that holds no case of the name runs
none and exits 0, so a step counts as run by what its case prints beside its exit status. A start without
`--ignored` runs none and exits 0 as well. Where the test harness cannot write to standard output ahead of
the case, a pipe whose reader is gone among them, it runs none and exits 101.

The gate file of the exercise `power-interruption`, which the cell holds outside this repository, lists the
steps of one cycle. In order they are `wipe`, `prepare`, `start`, `fill@instant`, `!interrupt`, `!await`,
`!start`, `check`, `stop` and `release`; `@instant` and the mark `!` are that file's own notation. `prepare`
takes the same place, behind the wipe and ahead of the first `start`, in a cycle of any exercise that starts
the cache's own owner.

- **`wipe`** runs the case `storage::device::spdk::hardware_tests::gated::commands::wipe`, which removes every
  entry of the state directory but its three lock files, `cell-lifecycle.lock`, `bind.lock` and `cell-node.lock`: the host-local record `authority`, the cache's other
  entries beside it (a retained refusal `authority-refused-*` among them), the records `cell-writes`, `cell-trip` and
  `cell-reading`, the mark `cell-trip-pending`, the cell's own records and the soak store's directory. It runs only once no command or owner
  still uses the state directory and the device of an earlier cycle is confirmed handed back, by a `stop` of
  the cell that ended with 0 or by a directory that holds no mappings record; a custody mark of this boot is
  no wipe's to clear, and the cell answers it with a reboot or with a `start` whose owner makes the proof of a
  quiet controller. "The crash exercise's cases" states that proof, and a `stop` that ends with 0 follows it.
  A mark of this boot that a removal left at an aside name, `cell-unstopped.<pid>.aside`, is no wipe's to
  clear either, and the cell answers it with a reboot: the owner's proof lifts the mark at its own name alone,
  and the bind of a later `start` refuses beside the aside entry. A `start` that takes up a standing binding
  binds nothing and reads no aside name.
  No command or owner uses the directory where
  every command of the cycle has ended, no unit of the cycle is active and no command holds the owner lock: a
  `start` reads the device and binds it for a time in which it holds neither. A directory that no cycle has bound holds
  no mappings record and stays open to a wipe. Where an earlier cycle bound the device, the wipe waits for
  that cycle's `stop` to end with 0: a `stop` whose release did not free the device ends with 1 behind its
  unit's end and keeps the mappings record for its next run, and a wipe there would remove the record of a
  device the host still holds bound. The cell then runs `stop` again, and where a custody mark of this boot
  holds `stop` at 1 it first reboots the host, or runs a `start` whose owner makes that proof, as the cell's
  own text for that mark orders. `stop`'s handback
  of the device is another act than `release`, the cycle's last step, which gives up the reservation that the
  cache's owner left on the volume; the end of a `release` says nothing of the handback. A wipe beside a held
  owner lock removes the lock's name, `bind.lock`, under its holder, and the next command then locks a new
  file that does not exclude that holder; beside an owner that records, it removes the record that owner
  still writes; and beside a `start` at its bind step, which holds neither and holds the directory's
  lifecycle lock, `cell-lifecycle.lock`, it removes that lock's name under its holder, so that another
  command locks a new file beside it, and the records that start reads and the report `cell-reading` it
  writes; it removes the name of that start's admission to the node and to the bind, `cell-node.lock`,
  under its holder in the same way. No command of
  the cell is started while a wipe runs. Where the cell cannot establish each of these, it leaves every entry as it stands. The state
  directory stands on the host's system disk.

  The case reads `KESTRIKE_CELL_STATE`, `KESTRIKE_CELL_RUN`, `KESTRIKE_CELL_CYCLE` and `KESTRIKE_CELL_LIMIT_S`.
  It opens the state directory as `prepare` does, takes the lifecycle lock and then the owner lock, each
  without waiting, and lists the active units of the run and cycle. It prints `wipe removed nothing: ` and
  its reason on the error stream, makes no removal of its own and exits 1 where a command holds either lock,
  where a unit is active or the units do not list, where a mappings record stands or its name does not read,
  where an entry stands at `cell-discard` or that name does not read, where the host's boot id does not
  read, and where a custody mark of this boot, or one that holds no boot's id, stands. The words
  `wipe removed nothing` are of the wipe's own removal. The taking of the owner lock stands ahead of these
  checks and does what it does for every command of the cell: it sweeps the staging files of an owner's
  records, a file at `mappings.tmp`, `authority.tmp`, `authority-refused-<digest>.tmp` or
  `authority-unconfirmed-<digest>.tmp` that the sweep reads as an owner's staging file, and the cell's lock
  tries to return a record parked at `cell-discard` to the name `mappings` where that record decodes and no
  entry stands at `mappings`. The return is an attempt. Where the sync of the directory behind the rename
  fails, the record stands at `mappings`, the taking ends with that error, and the wipe refuses by
  `the owner lock: ` and the error's kind. Behind a wipe
  that is turned down, a staging file that its taking swept is gone and no line of the wipe names it. A
  record that came back refuses the wipe as a mappings record where no unit of the cycle is active: the look
  at the units stands ahead of the wipe's looks at both names, and beside an active unit the wipe names the
  unit.
  Every other entry at `cell-discard`, a record that does not decode, a link and a directory among them,
  stays where it stands and refuses the wipe by a sentence of the wipe's own, which opens
  `an entry stands at cell-discard, so the device of an earlier cycle is not confirmed handed back`. The
  entry is evidence of an earlier cycle's binding, and the wipe keeps it. The wipe tells that sentence only
  where no entry stands at `mappings`, and there no `stop` of the cell ends with 0: its read of a standing
  binding refuses at `cell-discard`, and it ends with 1, whatever its read of the volume's block node gives,
  or with 2 where it refuses ahead of its release. The
  cell reads the handback on the host ahead of another wipe and ahead of a detach of the volume: the volume's
  controller stands on the kernel's `nvme` driver, and the volume's block node reads its serial. Behind that
  reading alone, and with no command of the cell running, the operator sets the entry aside at a free name
  outside the state directory and keeps it.
  Where a mappings record stands as well, the wipe names that record
  first, and a `stop` confirms nothing of the entry there either: over a record of an earlier boot it does
  not look at `cell-discard`, reads the volume's block node and can end with 0, 1 or 2; over a record of the
  running boot its release refuses at `cell-discard`, and it ends with 1 or 2. Where the name does not read,
  the reason is
  `the mappings file: cell-discard is unread: ` and the kind of the system's error.
  For the custody mark the case asks the judgment of an owner's
  admission (`OwnerLock::unmarked_boot` of `crates/kestrike/src/bind/boot_mark.rs`), which lists the
  directory for each name that a removal of the mark sets its entry aside to, `cell-unstopped.<pid>.aside`
  in any ASCII case, and judges each entry there and then the entry at the mark's own name,
  `cell-unstopped`. A removal that ended between
  its rename and its unlink leaves the mark at such a name. An entry at either kind of name that holds this
  boot's id or no
  boot's id, or that does not read as a regular file, refuses the wipe, and the reason, behind
  `a custody mark stands: `, opens with the entry's name. A state directory that does not list for those
  names refuses the wipe by the same words, with `cell-unstopped: listing: ` and the system's error behind
  them. The admission's judgment holds each entry it reads
  to the state directory's own mount, so a mark of an earlier boot on another mount, as a file mounted over
  its name is, refuses the wipe as well. The judgment changes no entry. Otherwise it removes each other
  entry, a directory with its tree and a link as the link itself,
  syncs the directory, releases both locks, prints one line, `WIPED` and a JSON object of `removed`, the
  count of the entries that the wipe took from the directory, those of its own removal and each staging
  file that its taking of the owner lock swept ahead of it, and `kept`, the three names, and exits 0. A
  custody mark of an earlier boot is removed
  with the other entries, at the mark's own name and at an aside name alike. It exits 1 as well where a
  removal or the sync fails, with the entries behind that
  one left, and where its line does not print. It exits 2 with the usage text for a word it cannot take, for
  a caller that is not root or whose PID namespace does not read as the host's, and for a state directory
  the cell's rule or the case's hold refuses, as `prepare` does. Taking the locks can create
  `cell-lifecycle.lock` and `bind.lock`, which stay. The case reads the commands that take one of those two
  locks and the units of its run's name: a command that holds neither and a unit of another name are the
  cell's to establish, as the conditions above state them.
- **`prepare`** runs the case `storage::device::spdk::hardware_tests::gated::commands::prepare` once in a cycle,
  behind `wipe` and ahead of the first `start`. A gated open reads the state directory's host-local record in its
  preflight and is refused `local` without it; this case lays that record for the cycle's first volume, and
  `replace` lays it again for a spare.
  Both starts of a cycle with no `replace` run with one list of words, so the writer is a step of its own. Its inputs:

  | Variable | Value |
  | --- | --- |
  | `KESTRIKE_CELL_STATE` | the state directory, by the cell's rule for its path, the room for `/owner.sock` included |
  | `KESTRIKE_CELL_INSTANCE` | the owner host's instance ID: `i-` and 8 or 17 lowercase hexadecimal digits |
  | `KESTRIKE_CELL_VOLUME` | the volume's ID as the mappings file records it: `vol-` and 1 to 17 lowercase hexadecimal digits. The cell's other kinds read the same variable in their own forms. |
  | `KESTRIKE_CELL_ATTACHMENT` | the control-plane attachment ID: 1 to 63 bytes of ASCII letters, digits and `-_:./` |

  The case opens the state directory once, behind the cell's rule, following no final link and waiting on
  nothing. Through that descriptor it takes the state directory's owner lock and lays the record with the
  repository's own writer, under the pair a gated open demands, the gate fixture's own. It reads the record
  back from the same directory, releases the lock, prints one line, `AUTHORITY` and the binding it laid as a
  JSON object, and exits 0. The record is laid where the case exits 0 and its line stands in its output. Where
  the path comes to name another directory behind that open, a link at its last name among them, that
  directory takes no entry. The open takes the path as it resolves at that moment, so a directory that took
  the last name, or a link above it that was retargeted, between the rule's read and the open leads it to a
  directory the rule never read. The case therefore checks the opened directory itself ahead of the lock file:
  its owner and mode, its own path outside `/run`, ancestors of that path that no other user can write, and
  the device directory's exclusion. It also reads the route of the path as configured again behind the open:
  no other user may write a directory on it or retarget a link of it. Behind those checks, and ahead of the
  lock file, it syncs each directory that holds a name of the opened directory's own path, the link-free path
  its descriptor gives, so that directory's own name is durable ahead of the record. It opens each of them
  as a directory and waits on none, so an entry of another kind at such a name ends the case with 2 and
  holds it at no open. The sync follows the opened directory's own chain of names; it reads no link of the
  path as configured, so where that path leads elsewhere by then, the names synced are the opened
  directory's and not the ones the path would reach. `start` and the cell's `check` hold the directory they
  open by its owner and mode: a directory that passes both, and that the path came to name between the rule's
  read and their open, takes their records.

  It lays once. Beside an `authority` entry that stands when it looks, readable or not, it leaves that entry
  as it stood and exits 1. Beside one that stands at its publish, having taken the name behind the look, it
  exits 1 as well and neither replaces the entry nor writes its bytes. An entry that takes the name behind
  the look and leaves it ahead of the publish refuses nothing. Its publish is a rename that replaces no
  entry, so the rule rests on that rename, whoever else writes the state directory. The second `start` of a
  cycle so meets the record the first met, where no other writer changed the directory between, and a
  record lost between the two starts stays lost: the second open is refused `local`. Both hold for a cycle
  that runs its steps in the order above. The case cannot tell a wiped directory from one whose record the
  cache removed.

  It exits 1 as well where it cannot take the owner lock, where the local record's check refuses the state
  directory, where its look cannot tell whether an entry stands, where the write returns an error, where the
  record does not read back and where its line does not print. A standard output that is closed is no such
  case: a write to it returns no error, so the case exits 0 there with the record laid and no line. Exit 1
  rolls nothing back. A line that does not print undoes no record: behind it the record that was read back
  is laid; behind a record that does not read back, and behind a write error, the entry may stand. A second
  `prepare` then exits 1 beside that entry until `wipe` runs, where no other writer changed the directory
  between. On an exit of 1 the
  cell cuts the cycle. It begins the next at `wipe` only once no command or owner still uses the state
  directory and the device of an earlier cycle is confirmed handed back, by a `stop` of the cell that ended
  with 0 or by a directory that holds no mappings record; a custody mark of this boot is no wipe's to clear,
  and the cell answers it with a reboot or with a `start` whose owner makes the proof of a quiet controller.
  That is the cell's condition for the step `wipe`, which states its
  grounds, the cell's answer to a mark that a removal left at an aside name, and what the wipe's own checks
  turn down beside, an entry at `cell-discard` among it. An exit of 1 for an owner
  lock the case cannot take, which prints
  `the owner lock: WouldBlock`, shows a command or an owner that holds the directory: the cell waits for that
  command, or ends that owner with the cell's `stop`, and wipes nothing while it holds.

  A record does not read back in two cases. A retained refusal of the cache for the same words, an entry
  `authority-refused-*`, outlived the wipe, which removes every entry of the state directory, the cache's own
  among them. Or a writer outside the owner lock removed the entry behind the write, and then no entry
  stands.

  It exits 2, ahead of the owner lock and with no entry written, for a word it cannot take, where the check of
  the state path against the cell's device directory (`/var/lib/kestrike-cell`) cannot read that directory or
  `/var/lib` for a cause other than an absent entry, for a caller that is not root or whose PID namespace does
  not read as the host's, a lookup that fails included, and for a state directory the cell's rule refuses or
  the case's hold refuses: a path that names a link or no directory by then, a directory of another owner or
  mode, an opened directory whose own path stands under `/run`, has an ancestor another user can write, or
  overlaps the device directory, a path as configured on whose route another user can write a directory or
  retarget a link, and a failed sync of a directory that holds one of the opened directory's names, an entry
  that is no directory at such a name among them. These
  checks come first, so a word the case cannot take exits 2 beside a standing record as well. Taking the
  owner lock can create `bind.lock`, which stays.

  The case checks the form of its words. An instance or a volume other than the one the mappings file records
  is laid all the same, and the first `start` then refuses the open as `local`. The attachment is compared
  with nothing: a gated open takes the laid record's own, so any word of the form passes.
- **`start`** and **`!start`** run with one list of words: the variables of the cell's usage text and, with an
  instant, `KESTRIKE_CELL_ARM` and `KESTRIKE_CELL_INSTANT`, stated below. `!start`, the start behind the
  interruption, makes the reading stated below ahead of its bind. Both run one build of the test executable:
  a cycle ends with the build that seeded it. The cycle's first tenure seeds the volume record with the layout
  it sized, and a later tenure whose own sizing needs another entry cap is refused `sizing-carried`, ahead of
  recovery. An unchanged workload file can meet such a record, since the entry cap is the greater of twice the
  shape's keys and the sum of those keys, the tenure's PUT cap, the slots for retired objects and one, and
  the PUT cap is the tenure's PUTs in flight: the workload's `rates.concurrency`, 2 at the least and, on the
  kinds `nvme` and `hdd`, the PUTs of the host's plan for the kind at the most. With
  `verification/measurement/targets/workload-ebs.json` and 32 keys, a build that sized every tenure for 2 PUTs
  seeded 187 entries: the 64 keys of the shape (twice the key count), 2 PUTs, 120 slots for retired objects
  and one. A build of this tree needs 193 at the file's concurrency of 8, so its second start of that cycle is
  refused. The seeding tenure reads the volume record again behind its seed, and is refused as well where
  another writer replaced the record and a read returns a difference that it compares. The first read is the
  one that its write of the host's instance into the seeded attach is conditioned on: a record that names
  another shard or holds other attachment events than the tenure seeded ends the tenure `store`, with no
  write. The second is the preparation's survey, behind that write: where it reads the tenure's role as the
  shard's owner, a record of another layout than the one the tenure sized, a larger prefix included, ends the
  tenure `sizing-carried`, ahead of every write of the cache's fresh sequence, since the tenure built its
  storage and checked its pool for the sized layout alone. A layout that the incarnation's role read, behind
  the survey, returns otherwise than the survey read it ends a tenure of an unchanged owner role `sizing`,
  ahead of the same writes, and none of the three checks reads a volume record that changes behind that read.
  A refusal restores nothing: the replacing volume record stays in the store beside the other records the
  tenure seeded, and the next start builds its storage from that record's layout only where its own sizing
  carries it.
  The seeding start binds its instance on the volume record's first attach entry by one write of its own,
  behind the seed. A start that ends between its seed and that write leaves the entry with no instance. A
  later start makes the write ahead of its sequence where a start record of an earlier ordinal of its run
  and cycle, `cell-gated.<ordinal>`, reads, it reads the fresh owner's role at generation 1, and the first
  attach entry is its own host's and names no instance. A cycle's first start leaves the entry of a store
  that stands as it finds it. The later start's write stands behind its survey and is held to the volume
  record that survey read, as the seeding start's is held to the record it seeded: where the read that the
  write is conditioned on returns a record that names another shard or holds other attachment events, the
  later start ends `store` as well, with no write.
- **`fill`**, the cell's case of that name, prints one line behind its last act, `FILLED` and a JSON object of
  `acts`, the count of the pattern's acts it wrote, and `session`, the session of the tenure that answered
  them, and exits 0. A fill that ends with another status prints no such line.
- **`check`** runs the case `storage::device::spdk::hardware_tests::gated::commands::check` with the words of
  both starts, behind `!start`. Its lines and codes are stated below.
- **`replace`** runs the case `storage::device::spdk::hardware_tests::gated::commands::replace` in a cycle of
  the exercise `replacement` on a volume that several hosts can reach, between a `stop` that ended with 0 and
  the next `start`. [The step replace](#the-step-replace) states its words, its requirements and its record,
  and the step that `check` runs under this event.
- **`release`**, the cell's act of that name, is the cycle's last step: the cache's own owner leaves a
  reservation on the volume that no gated case releases.
- A clean stop of the cell's own owner that is cut with `owner-authorization AlreadyExists`,
  `owner-scope AlreadyExists` or `owner-file AlreadyExists` was refused by an entry at the name or at the
  staging name of one of that owner's three custody records. Behind a refusal at the staging name the line
  carries a colon and the writer's text behind the kind, and that text names the staging entry: for an entry
  that stood ahead of the write it reads
  `owner-scope AlreadyExists: the staging name "cell-owner-scope.tmp" in <directory> holds an entry this write did not make: <cause>; the write leaves that entry and the record as they stand`.
  For the two records of the state directory, `<directory>` reads as a descriptor's path, as
  `/proc/thread-self/fd/<n>/.`, since the owner writes them through the state directory it holds open.
  Behind a refusal at the record's own name the line ends at the kind.
  The names are `<SHA-256 of the device's serial>` in the device directory (`/var/lib/kestrike-cell`) and
  `cell-owner-scope` and `cell-owner` in the state directory, each with `.tmp` behind it as its staging name;
  `owner-file` covers the retirement of the device directory's record as well as `cell-owner`. With no unit
  and no command of any cycle on the volume running, the operator reads both names of each record with
  `stat`, which follows no link. A stop that was killed between its link and its rename leaves, at the
  staging name, a regular file of the cell's user with one name that holds one whole line of the record; the
  record at the name without `.tmp` can be absent or older then, and neither forbids the removal. The
  operator removes that staging file alone and syncs its directory. An entry of another type, user or
  content at either name stays as it stands, with the cycle cut, until its origin is known: a record that
  another writer or a person put there reads like a cut write's.
- A command of the cell whose refusal holds
  `soak-store.retiring.tmp, the retirement marker's staging name, holds an entry`, or the same words for
  `soak-store.keeping.tmp` and the keep marker, found an entry in the state directory at the staging name of
  one of the soak store's two markers, `soak-store.retiring` and `soak-store.keeping`. A marker's writer that
  was killed between its link and its rename leaves the marker's whole file at that name, and no command that
  runs this admission removes it. Inside a gated cycle the remedy is the step `wipe`, which removes the file
  with every other entry of the state directory but its three lock files. Where a state directory must not be
  wiped, the hand that runs the cell's commands removes that one file once no command of the cell holds the
  owner lock.
- The exercise sets `KESTRIKE_CELL_KEYS=32` on each command that reads the pattern or holds the count to the last
  start's record: both starts, `fill`, `reuse`, `check`, `mark`, `probe` and the takeover's `pending`, `successor`,
  `overwrite`, `readback` and `late`. The
  workload file gives the pattern's classes and weights and no key count. Unset, the
  count is 2048, which a gated `start` refuses with 2.
- A gated command refuses a composed workload file, as `verification/measurement/targets/workload-ebs-full.json`
  is, at its parse with `KESTRIKE_CELL_WORKLOAD: composition: the key is unknown`: the composed measure alone
  reads that member, and a gated cycle runs over a file without it.
- The workload file's `rates.concurrency` is the tenure's PUT width. A tenure holds that many PUTs in flight,
  2 at the least, and its attach needs a receive-write buffer for each of them and one more. On kind `ebs` the
  arena a gated tenure places holds 16 receive-write buffers at every width, so `start` exits 2 for a width
  above 15, or above 11 where the start is given a takeover's form, ahead of its launch and of the device's bind,
  as the owner does ahead of its tenure. On the kinds
  `nvme` and `hdd` the tenure places the buffers of the host's plan for the kind and holds at most the PUTs of
  that plan: 23 on `nvme` beside 64 receive-write buffers and 32 on `hdd` beside 96 receive-write buffers. A wider
  workload starts there at the plan's count, and the owner's `CONNECT` line states the count as
  `fills_in_flight`. A plan that states fewer than 2 PUTs for the kind ends `start` with 2, and the refusal
  names the kind and both counts.
- An order that reads the owner's statuses sets `KESTRIKE_CELL_ENDINGS=record` on the cycle's gated `start`
  steps, and a gated run copies each `cell-endings.<start>` beside the ledger; the wipe removes them. A
  missing file is no zero, and no comparison of times joins an armed run with an
  unarmed one. The file is one start's, and an armed start leaves none where its tenure ended no fill and no
  invalidation, was cut ahead of its first line or could not create the file: read whether a start was armed
  from the words its order gave that start, and never from a missing file. "The endings record" below states
  the input, the file, its members and the write's place.

## The two words

| Variable | Value |
| --- | --- |
| `KESTRIKE_CELL_ARM` | `event`, or unset: the gated `start` and its owner read `KESTRIKE_CELL_INSTANT` for a state of the write path. `control`: they read no such state, whatever that word holds, and the tenure runs unrecorded. The arm is the writes record's alone: the crash exercise's reader knows none, so a crash's instant arms its hold under either arm, and a word of neither list exits 2 under either. |
| `KESTRIKE_CELL_INSTANT` | unset, or one of the nine names below. An empty word and a word of a crash's instant (`payload-write-outstanding`, `suffix-write-outstanding`, `streaming`, `walk-done`, `unit-written`, `units-verified`, `publish-submitted`, `publish-committed`, `late`; the crash exercise's reader in `instants.rs` takes them) name no state of the write path. Of the near pair, `suffix-write` is a state of the write path, read under the event arm alone, and `suffix-write-outstanding` is a crash's instant, read under either arm. Another word exits 2 through one refusal: at the `start` and the owner under either arm, with the crash reader's line, `KESTRIKE_CELL_INSTANT: it admits one of payload-write-outstanding, suffix-write-outstanding, streaming, walk-done, unit-written, units-verified, publish-submitted, publish-committed, late`, and the gated module's text of the two words beside it, which lists the nine; at the `check`, which calls the reader of the nine alone, under `event`, with that text. The `check` reads no crash: under `event` it also exits 2, with that text, for a word of a crash's instant, which names no state for it to judge by. That `check` is `gated::commands::check`. A crash exercise's cycle is judged by `gated::crash::check`, which reads no instant's word and takes each interrupted start's instant from its `cell-armed.<ordinal>` record under either arm. |

The nine names are `activation-write`, `root-slot-write`, `root-slot-landed`, `segment-write`, `segment-landed`,
`header-write`, `header-landed`, `suffix-write` and `suffix-landed`. `root-slot-landed` names the completion of a
cold open's second write into the root area, the point of a kind with no activation record; the network-disk kind
holds one, and its `start` and owner exit 2 for the word.

The variable has two readers, and a word is routed by the list that holds it. The `start` and the owner
observe the variable once and route that one value. They call the crash exercise's reader first and hand it
the value with a word of the nine read as absent, so it names
no crash; the reader of the nine reads an empty word and a word of the crash's list as no state. The two
lists share no word, and a case walks both as they stand and holds each word to exactly one reader. So a
command arms the writes record or a crash's hold, never both, hands its owner's unit the settings of that one
reader alone, and ends at that first read for a word of neither list, with the one refusal the table states;
a timeout given beside a word or a point that arms the writes record, or beside a takeover's form, is refused:
a `start` that is given
`KESTRIKE_FIS_TIMEOUT_US` and either, under `event`, a word of the nine that this kind takes or, under either
arm, a point of `KESTRIKE_CELL_POINT` exits 2 ahead of its
bind, with a line that names the timeout's variable and the word or the point, since the read at a hold is
specified with no bound. So does a `start` that is given the timeout and a form of `KESTRIKE_CELL_TAKEOVER`,
with a line that names both variables: the takeover's tenure runs over its recording disk, for which no
tenure under the timeout is specified, and the owner refuses that pair as well.
A command that calls the crash exercise's reader by itself, with no such routing ahead of it, refuses a word
of the nine with that reader's line.

The arm's word has two readers as well: the cell's own reader of a command's exercise, and the gated
module's, which reads it for what the command arms or judges by. The `start`, the owner and the `check`
each observe `KESTRIKE_CELL_ARM` once and hand both readers that one value, the `start` and the owner
behind the crash's read, which knows no arm. So the `check` prints no verdict that the cell's check gave
under another arm than the one the case judged the reading by.

Under `event` with a state of the write path, `start` hands both words to its owner's unit. Under `control`,
and with no such state, the unit gets neither word of the writes record, and the tenure runs
unrecorded and leaves no
`cell-writes`: the unit unsets the arm's word, and the instant's word too unless it is a crash's, which the
unit then gets for the crash's reader alone. A refusal of `root-slot-landed` and of a standing `cell-writes` prints the gated module's text
of the two words ahead of the cell's usage text.

## The endings record

`KESTRIKE_CELL_ENDINGS=record` arms the record; unset or empty leaves it off, and another word exits 2. The
gated `start` and the owner read the variable apart from the two words above, and `start` hands it to its
owner's unit only where it is set: the unit of every other start unsets the name, so a word that the service
manager holds arms no owner. Off, the owner's serving turn builds no line and writes no file.

Armed, the owner leaves one JSON line in `cell-endings.<start>` (the start's ordinal) for each fill and each
invalidation it ends, in the order of the ends: what the end held ahead of its fold into the reply's `acked`,
`refused` or `error`. A get has no line. The file stands in the state directory at mode 0600 and is created
at the tenure's first line, with its directory synced, so a tenure that ended no fill and no invalidation
leaves none. The members, in the line's order:

| Member | Value |
| --- | --- |
| `form`, `run`, `cycle`, `start` | the cell's form, the run, the cycle and the start's ordinal |
| `session` | the tenure's session |
| `seq` | the line's place in its record, from 0 |
| `op`, `key`, `version` | `fill` or `invalidate`, and the request's key and version |
| `arrival` | the count of the requests of that operation, key and version the tenure was handed, from 1 |
| `ending` | A put: the client's `published`, `failed`, `not-started` or `unknown`, or the operations' `late` (the wait passed ahead of the client's admission), `unsent` (the client refused the call), `cancelled` (the client still held the put one backstop past its wait) or `shape` (the client refused the prepare or a supply). An invalidation: `acked`, `late` (the wait passed with no acknowledgment) or `unsent` (the client refused a send, the first or a resend). An invalidation's `late` and `unsent` state no acknowledgment and not that the owner applied nothing: an earlier send may have reached it. A request ended at its start, with no frame sent: `unstarted`. |
| `status` | beside `failed` alone, the number the owner sent. The record states the number and no meaning of it: what a number means is the owner's code at the run's commit. |
| `phase` | for a put the client admitted, the operations' own stage at the ending: `begin` (no PREPARE taken), `reserve` (the PREPARE taken and no fragment: the owner's reservation or priming) or `data` (a fragment taken: the data or the publication). The stage states what the client had taken and no more: `reserve` does not show that the owner received the PREPARE, and `data` shows that the owner's READY reached the client, not that the owner took a fragment. |
| `turn_us` | the reading of the cell's clock, `CLOCK_MONOTONIC` in microseconds, that the serving turn took behind its poll of the operations. It is one reading a turn, which each end the turn settled shares, and the reading a hit's reply carries as `at_us`; it is no reading of the turn clock that the open record's `first_publish` states under the same name, and readings compare inside one boot alone. |

A member with no value is `null`, never 0: `status` beside every other ending, `phase` beside every other
end, and `turn_us` where the clock gave no reading.

The serving turn appends and syncs a line at its end, behind the channel's own turn. Where no drain stands
and the stream takes the whole reply, the reply's bytes reach the socket ahead of the line's sync; whether
the client has read them by then the owner does not wait to learn. What the stream did not take of a reply,
a part of it or all, is offered again in each later turn that runs the channel, behind that sync, and a
drain that stands by then or a connection that ended drops it: the line then stands with no whole reply. An
act the owner ends in a turn where a drain stands, one whose drain stood ahead of the channel's turn, has
its line and no reply: such a turn runs no channel, and the drain's end drops the reply. So has an act that
ended in the poll in which the operations' link failed: that turn returns the fault and runs no channel.
Each line holds the owner's turn for its append and its sync, and the tenure's first for the file's
creation: the state directory's file system sets how long, nothing bounds it, and an armed start's statuses
and times are taken under that load.

A line that cannot be appended or synced latches the record: it takes no later line of the tenure, every
reply goes out as before, and the owner tells the cause once on its error stream, behind its serving. The
file holds no mark of a latch. A record that latched at its creation left no file of its own, or an empty
one where the directory's sync failed; one that latched at an append ends in the part of the line the file
took; one that latched at a sync ends in that whole line. So a whole last line shows neither a record that took every end
nor a sync that passed, and an owner cut ahead of the end of its serving tells no cause. A tenure cut ahead
of a line lacks it, and one cut inside a line leaves bytes with no line feed behind the last whole line, as
a failed append does. The record appends to the file it created and does not hold its name to that file
ahead of an append, as `cell-writes` does: a record unlinked, replaced or cut short beside its owner keeps
taking lines that its name no longer holds. The lines join nothing: a line names no try of a fill and no
ledger row.

## The takeover's word

`KESTRIKE_CELL_TAKEOVER` arms the exercise in which a former runs a stream of writes of known bytes and a successor
preempts its registration. The stream aims at writes in flight up to the former's end, and no record shows that it kept
them so. The word names the form of the takeover. The exercise of the section "The takeover's cases" is another one: there the
provider detaches the former's volume ahead of the successor's start.

| Word | Form |
| --- | --- |
| unset or empty | no takeover. The tenure runs as it would without the variable and leaves no record of it. The `start` and its owner still read the tenure record of each earlier start that left an owner's record, and exit 2 where one does not read or is of another run or cycle. |
| `self` | the former's own host starts again and preempts its own registration |
| `foreign` | the second host of the pair preempts the former, which tries nothing more at its end. Its stream goes on behind a lost registration until a terminal deposes it or its tenure ends |
| `refused` | as `foreign`, but the former then writes once more to each named extent |

A former's tenure runs alike under the three words but for two things: under `foreign` and `refused` its pending
records list its store, and under `refused` its disk tries each named extent once more at the hand-back
([`late`](#late)).

**The second host's start.** For `foreign` and `refused` the successor is the second host's: `successor_start` and its
owner take the two words as the gated `start` and owner take the three, for the same shape, and `successor_start` hands
the word to its unit. They exit 2 for `self`, whose successor is the former's own host, and `successor_restart` and its
owner exit 2 for each of the three, all ahead of the takeover's five words and of any launch. They exit 2 as well for
`foreign` and `refused` beside a held instant or beside the instant `late`, and so does `successor`. The commands read
their own words there and nothing of the former's run: that the former was armed with no such instant is the caller's to
check, ahead of counting the cycle. `KESTRIKE_CELL_INSTANT` names a held one by `payload-write-outstanding`, by
`suffix-write-outstanding`, by each of the five words of "The instants of a capture pass" and, in the arm `event`, by
each of its nine states of the write path, and
`KESTRIKE_CELL_POINT` by each of its words. In the arm `control` a state of the write path arms nothing, so these
commands take the word.

In these two forms the former stays attached and serves up to the fence. The product's takeover starts from a mark that
the zone loop writes behind a detach alone, so the exercise makes that mark: it gives `successor_start` an end time and
two listings that leave the former's instance out, in the place of the provider's readings, and the start plays the
zone loop's acts `end` and `mark` on them. The made words are a false word of the control plane. Four rules hold:

- Made words go to a start armed `foreign` or `refused` and to no other. A start with no form gets the provider's
  readings, with one exception: the cut's `takeover` ([The two exercises](#the-two-exercises)) gives made words to a
  start with no form, since a form gives a tenure another shape. So a record with no `detach`
  names a detach by its caller's word alone, and the cut's is no evidence of one. Ahead of any other start with no
  form the caller holds the end time and both listings to the provider's own answers. A cycle that gave it other words
  is no result, and the wipe takes the second host's directory.
- An armed start never stands behind a detach of the former.
- The mark is made by this test build alone, into the carried copy of the store alone, for the cell's dedicated volume
  and its four named extents.
- The caller gives the five words: the cell's act that starts the second host's owner. No command here can tell made
  words from the provider's, so the word decides what the record says of them.

The record `cell-successor.<ordinal>` of such a start says so, a refused one's too: its `zone_loop` and its `writers`
each hold a sentence of their own and its member `detach` reads `none`.
[The successor's cases](#the-successors-cases) state them. The rule on one
form a cycle holds the second host's starts to one another. Its directory holds no record of the former's form, so no
start there holds its word to the former's. The `check` does, by the word that the carried boundary record states.

The steps, in order: the former's `start`, `fill` and `pending`; the copy of its store, behind the printed line
`PENDING`, while it serves and its stream runs; `successor_prepare` on the second host; the provider's listing of the
volume's attachments; `successor_start`; that listing once more; `successor`, `overwrite` and `readback` on the second
host; `late` on the former's host; `mark` and `probe` there; the copy of the former's `cell-open.<start>`, `ledger`,
`cell-pending.<start>` and `cell-boundary.<start>` to the second host; and `check` there while its owner still serves
([The boundary and the check of the two forms](#the-boundary-and-the-check-of-the-two-forms)). No `fill` runs behind the
line of `pending` on either host. A `pending` that printed no line gives no store to copy: it may be asked again
while the same start serves, and else the cycle ends with `stop`. In the teardown of a cycle that got as far as its
`check`, no `stop` runs on either host ahead of two records on the former's: the pending record that states the stream's
end, and `cell-end.<start>` with a cause that states no requested stop. The first can stand while the tenure still runs,
and a `stop` ahead of the second would give that tenure an end of its own. Then each host's `stop` runs, the caller
clears the volume's reservation, and the former's `stop` runs once more, as behind the cut's `takeover`. The displaced
former left a failed end record, so its `stop` ends with 1 each time: a state directory that then holds neither a
mappings record nor an entry at `cell-discard` shows that its device went back.

**The former's store is not held quiet.** It serves behind the line of `pending`, and a capture of its checkpoint can
still publish there. So three members list the store, each as `{"name", "sha256"}` for each file in the order of the
names: `store_files` of `cell-pending.<start>` as `pending` prints it, `carried` of `cell-successor.<ordinal>`, and
`store_files` of `cell-pending.<start>` once that record states the stream's end. The caller keeps the printed line,
since the record of the stream's end takes its record's name. It compares the three, and a
cycle whose listings differ in a name or a digest, or of which one is null, is no result. No command here compares them.
A listing reads one file behind the other while the former serves, so it is of no one instant. It reads the directory
that stands at the store's name then, and no command holds that to the one that the owner has open. Equal listings show
the same names and bytes as those three readings found them and no more. The former ends by itself behind the preempt, and
its record then states an end, which the caller waits for inside `KESTRIKE_CELL_LIMIT_S`, with `cell-end.<start>` beside
it: a cycle whose records state
none by then is no result. The line `LATE none` shows nothing of that end.

The `check` of the two forms holds the named extents of the two hosts to one another: the `range` members of the second
host's `cell-overwrite.<start>` and `cell-readback.<start>` are the four `extents` of the former's
`cell-pending.<start>`. Two byte bounds that one device fits give two sets, and a cycle whose sets differ is no result:
its checks read blocks that the former never wrote.

The caller also records how many instances hold the volume attached at the preempt, as the attachments themselves read
in that cycle: by the provider's two listings, the one ahead of `successor_start` and the one behind it, whose preempt
stands between the two. Each names both instances, and the caller keeps both with the cycle's records. A cycle is cited
with that count, and one whose count is unread, or whose two listings differ, counts with neither one attachment nor
two.

The gated `start` and the owner act on the word, and `start` hands it to its owner's unit only where it is set.
Another word exits 2 with the variable, the value and the three words, there and at `fill`, `reuse`, `kill` and
`check`, ahead of every act of the command. `fill`, `reuse` and `kill` hold the word to no start: they act alike for
the three. The two commands `check` do not: the section on `successor` and the armed check states what each takes.
The gated `start` and owner of a kind that
one host alone reaches exit 2 for each of the three: no owner of such a disk takes a registration that a
successor could preempt.

The `fill`, `reuse`, `kill` and `check` that refuse another word are those of the module `gated`. These commands do
not read the word and act alike for every value of it, so a misspelled one goes untold there: `wipe` and `prepare`;
the cell's own `fill`; the `fill`, `reuse`, `kill` and `check` of the kinds `nvme` and `hdd`
(`cell/binding/kinds/gated.rs`), whose `start` and owner refuse each of the three words; and
`returned_start` and `returned_owner`, the two commands of a returned host.

Every start of a cycle takes one form. The owner that enters a start leaves `cell-takeover.<start>` with the
form, under the owner lock and ahead of its tenure record. A start that was given no form leaves none, and its
owner refuses one that stands. The record names its start by the SHA-256 of that start's record. A `start` behind
a start that entered a tenure under another form, or under none, exits 2 ahead of its launch, whatever became of
that start's open, and an owner exits 2 ahead of its first custody step. A change of form takes a wipe. An entry
at that name shows no entered tenure, so no reader of owner records counts it. The cell's own `check` exits 2 over
a cycle in which a start left that record or one of the recording disk's five, with no `RESULT` and no report, and so
does this module's `check`, which runs it: the crash exercise's `check` judges such a cycle. Four limits:

- `start` reads the history that stands ahead of its launch. Where another start enters between that read and the
  launch, the owner's own read refuses, and the start has bound the device and launched a unit by then.
- `returned_start` reads that history once, ahead of its launch and as a start of no form, and `returned_owner` does
  not read it again: where an armed start enters behind that read and ahead of the returned owner, a tenure of no form
  follows it, each later start of the cycle is refused, and the cycle counts for no result.
- The rule compares the records of one state directory.
- An absent form record reads as no form. The rule refuses that start where another start's record, or a record of
  the recording disk (`cell-pending`, `cell-fence`, `cell-overwrite`, `cell-readback`, `cell-late`), contradicts it. Where no
  such record stands, a lost form record goes unseen, there and at both checks, the cell's own and the
  crash exercise's, which read the same records.

The owner of a start that was given an instant leaves `cell-armed.<start>` with the instant in the same step,
behind the form's record. An owner that its clock, its form or the owner lock refuses leaves none. Where an
entry stands there that is not this start's, or that stands for a start given no instant, the owner exits 2
ahead of its first custody step and the entry stays.

An armed tenure runs over a shape that ends 16 KiB below `KESTRIKE_CELL_BYTES`. The four units of 4 KiB at the
end of those bytes are the named extents: no object, delta or checkpoint of an armed cycle's cache can lie there.
The owner's driver keeps its cap at `KESTRIKE_CELL_BYTES`. What the four units hold ahead of the exercise's first
write is unknown, since a wipe clears no byte of the device.

### The recording disk and `pending`

An armed owner runs its tenure over a disk of the harness's own, between the cache's cap and the driver.
The driver stands under the cap of `KESTRIKE_CELL_BYTES`, and the disk takes the named extents from it. The disk
passes every command and every terminal of the cache through unchanged. It issues writes of its own to the
named extents, under four tokens that no command table can issue and that it refuses to any other caller, and keeps
their terminals. The armed driver
starts with four queue slots beside the cache's table depth; a driver that grants fewer refuses the start with
`takeover-depth`, and a cap that leaves the four units no room above the tenure's shape refuses it with
`takeover-bound`. An armed arena keeps four fill buffers for the disk, so an armed start admits a PUT width four
buffers lower than an unarmed one.

The disk writes only when a command asks, but for the last tries of a former of the form `refused` ([`late`](#late)),
which come at the hand-back with no ask of their own. A command leaves its ask at `cell-takeover-ask.<start>`. The disk itself
runs inside the cache's pick of completions, and there it neither reads nor writes the state directory. A worker
thread of the armed tenure does both for it. The owner's turn hands the worker one piece at a time, a look for an ask
or a record to publish, and takes the answer at a later turn. So the disk's own file work holds up no pick and no
Report, however slow the state directory is, and delays an ask's answer. The hook of the instant still reads and
writes its own records there on the owner's thread, inside the turn. Two looks start at least 10 ms apart. At the
hand-back of the driver the owner waits for the worker's answer to each record it hands over and to the one look
that can be out: their count bounds the wait, and no clock does. The disk takes
an ask of the session that the start's accepted open record states, and of no other. Each ask states `started` too, the
SHA-256 of the record of the start that it asks, as `cell-takeover.<start>` holds it, and each answer repeats it. The
disk's side takes that digest of its own start once, at the tenure's entry, and takes an ask only where the two are
equal, ahead of any write: an ask that an earlier launch left under the same ordinal and session behind a partial wipe
has no block written. The command holds the answer to its ask by the digest as well, and takes no standing record of
another one.

`pending` runs behind the fill, on the host of the former, with the fill's `KESTRIKE_CELL_KEYS`. It waits until the
owner's record shows the journal idle: certified and
persisted to its end, with every acknowledged act owed and no act in flight. A checkpoint's capture or publication
can still run or start behind that, so the line shows no quiet store: in the forms `foreign` and `refused` the caller
discards a cycle whose three listings above differ or are missing, and equal ones do not show that nothing moved
between them. Then `pending` asks the disk to keep one
write submitted for each named extent, and prints `PENDING <record>` once four writes that the driver took are out
together, behind a pick that offered them to the device. It exits 1 with
no line where the journal or the record does not come inside `KESTRIKE_CELL_LIMIT_S`, which bounds each of the two
waits by itself, and at once behind a refused open, where the record of its ask states a stream that has ended, another session, another start record or other extents, and where it cannot sync the state
directory ahead of its line. A `pending` that exits 1 at its limit leaves its ask in the state directory, and the
disk can begin the stream for that ask behind the command's end. In the forms `foreign` and `refused` it exits 1 with
no line as well where the record states no whole listing of the store or no one reading of the ledger, and where that
reading is of no whole rows of this cycle's ledger. A further
`pending` gets a listing of its own. The ledger's reading is the first answer's for the whole stream, stated under
`ledger` as `bytes` and `sha256`: a stream whose answers found two, or none, states null from then on, and no further
`pending` of it mends that. It exits 2 where
`KESTRIKE_CELL_TAKEOVER`
is unset or names another form than the start it asks was given, and for a workload that lies in the state
directory. It takes no record for an answer that does not state the four writes out together. The command's own sync of
the state directory stands ahead of its line, as for each command that asks the disk. Behind a sync of the owner's that
failed, a record that was printed can still be gone after a power cut, and the cycle then gives no result.

`cell-pending.<start>` is one JSON line:

| Member | Value |
| --- | --- |
| `form`, `run`, `cycle`, `ordinal` | the cell's form, the run, the cycle and the start's ordinal |
| `started` | the SHA-256 of that start's own record. The armed check holds it to the start record that stands at the ordinal |
| `session`, `ask` | the tenure's session and the number of the ask it answers |
| `extents` | the four named extents as `[start, end)`, in bytes of the device |
| `first` | the sequence number of the stream's first write |
| `together` | whether, at a pick that offered them to the device, the driver held one accepted write on each of the four named extents together. The disk sets it by that finding alone. It stays `true` for the stream through a further ask and in the closing record, and a stream that ends with no such pick states `false`. It says nothing of whether a write was still out at the former's end. The armed check counts the record only where it reads `true` |
| `ended` | `null` while the disk may still submit, and for good where the owner was killed, where its driver was never handed back or where the disk could not confirm the closing record. Behind an end that the disk saw: `submitted`, the count of the writes, one whose submit unwound among them; `terminals`, how many ended with each raw status, each entry a `status` (`{"nvme": n}` or `{"kernel": n}`) and its `count`; `outstanding`, the writes with no terminal that the disk counted. Each of those may have landed, and may still land until the driver's stop is proven: neither that stop nor a pick of the driver that unwound is a terminal. The disk states the end on its desk at once, with each write still out as outstanding; that record is on file at the owner's next turn that finds the worker free, or at the hand-back. It goes on counting, and states the end once more behind the last terminal or the hand-back's wait, also behind a pick that unwound. The armed check counts a record that states an end only where `outstanding` is above 0 or a terminal's status deposes the owner. In the forms `foreign` and `refused` such an end does not show that a write was out at the preempt: one that the former submitted behind it ends with a conflict as well. A reader takes no end that does not add up: each status counts a write, no more than four writes have no terminal, the two together are `submitted`, and a stream that was `together` submitted no fewer than four |
| `store_files` | in the forms `foreign` and `refused` alone: this state directory's `soak-store`, listed by the worker directly ahead of the record as `carried` of `cell-successor.<ordinal>` lists its copy, or `null` where it was not read whole or where its rows take more than half of a record file; a reader takes no listing past those bounds. The first record of the stream's end has a listing of its own, and the later ones of that end repeat it. It costs the worker's thread at least two readings of the directory a tenure, each under the bounds of `carried`, and a look for an ask waits behind one. That thread runs on the owner's CPU, so a listing's time there is taken from the owner's turns |

A block repeats one word of 64 bytes: `pending` and a zero byte, then the session, the extent's index and the
write's sequence number, each a little-endian number of eight bytes, and then the first 32 digits of the record's
`started`. Two runs on one volume can repeat the first four, and that digest covers the start's own readings of its
clocks: so a block that an earlier run left in a named extent is none of this one's. The stream ends for the tenure at the first
status that deposes the owner, on a write of the disk or on a command of the cache, at the driver's loss, at the
first request for the driver's stop, at a pick of the driver that unwinds, at the owner's turn that takes the
worker's word of a record it could not confirm, and at the tenure's hand-back. No later
ask begins another. A record whose publication fails ends the tenure with `takeover-record`, so its owner leaves no
clean end. The worker ends with that failure: it publishes no record behind it and looks for no ask. A pick or a submit
of the driver that unwinds at the hand-back ends the tenure with `takeover-pick`, behind the rig's stop of that driver,
and the owner tells what it said. A tenure that ended with another cause keeps that cause, and its owner tells of
the record or the unwind in one line. The buffer of a write with no terminal returns to the arena behind a proven stop
of the driver. For a write that was out as a pick of the driver unwound that is the rig's stop alone: neither a later
terminal nor the driver's own word of a stop returns its buffer.

### `overwrite` and `readback`

Both run on the host that serves behind the takeover, and ask that tenure's disk. `overwrite` ends a stream of
the tenure's own. Once no write of that stream is out, the disk writes a verified block over each named extent
and reads it back behind its write. The command prints `OVERWRITE <record>`. `readback` waits until
`KESTRIKE_CELL_READBACK_MS` have passed behind that record's time (2,000 where unset; below the command's
limit), has the disk read each named extent again and prints `READBACK <record>`. It is exit 1 with no line where
the tenure that serves wrote no overwrite record, where a stream began behind that overwrite and so wrote over its
blocks, and where the overwrite's record states a time ahead of the command's clock. Like `pending`, both end with 1
and no line where they cannot sync the state directory ahead of it. Both take the cycle's `KESTRIKE_CELL_KEYS` and
`KESTRIKE_CELL_SEED`, and exit 2 where `pending` does; `readback` exits 2 for a wait it cannot take as well. `readback`
writes the wait that it was given into its ask as `asked_wait_us`, in microseconds, and the disk copies it into the
record unchanged. It names the overwrite that it waited on there too, as `overwrite_ask`, by the `ask` of that one's
record. The disk keeps that number beside its verified blocks and reads only where the two are equal: behind a further
overwrite, an ask that names the earlier one gets no read and no record, and its command ends at its limit. The record
states the number that the disk keeps. No other ask and no other record states either.

An exact readback is a result only where the disk itself waited as long as the command was asked to, by its
`waited_us` beside its `asked_wait_us`, and where the overwrite whose record stands behind it is the one that the
command waited on. A record that repeats another wait than the ask's, or names another overwrite, is no answer. The command
exits 1 with no line elsewhere, and the record stays in the state directory with the wait that the disk made. A record
of another session than the start's accepted open or of another start record, or one that does not state the four named
extents in their order with an equal extent only behind a whole transfer, is neither an answer nor a base: both
commands exit 1 with no line, ask for nothing and leave it. `pending` holds a standing `cell-pending.<start>` to the
same. A record or an ask that lacks one of its members ends a command in the same way, and the disk takes no such ask:
no member has a default. `pending` reads the standing ask, `cell-overwrite.<start>` and `cell-readback.<start>` behind
its wait for the owner's journal: where one of those three lacks a member, it can have asked the owner by the time it
ends, and it has asked the disk for nothing. So a record that a build ahead of a member left is refused, and its cycle
is run again.

Each of the two exits 1 with its line where an extent failed: a command on it ended without success, or its read found
another byte. Where no extent failed and a command was never tried, as a read behind a status that deposed the owner, it
exits 1 with no line and says so: the record stands and is no result. The one status serves both, and the line
`OVERWRITE` or `READBACK` tells the failure from no result. A write of the former that lands behind the verified block and ahead of a read shows in that
read, and the record names the write by its tag, its session and its sequence number. A write that lands ahead of
the verified block, or behind the last read, shows nowhere. The record of an unequal extent stays: a further
`overwrite` or `readback` of that tenure exits 1 with no line and asks for nothing. An ask that stood before that
record did gets no answer, since the disk takes none for a check behind the first unequal extent, and its command ends
at its limit.

Behind the first status that deposes the owner, the driver's loss, a record that the worker could not confirm, the
first request for the driver's stop, a pick of the driver that unwinds and the tenure's hand-back, the disk submits no
further command for either. Behind the first three a running check ends with the terminals of its commands that are
out, and its record states an extent that was not read as unequal; where a lost driver gives no such terminal it states
no record, and behind a record that was not confirmed the worker publishes none. Behind the last three it states none.
A tenure whose cache holds no command at its close hands the driver back with no request for its stop, so the hand-back
can find a check under way.

`cell-overwrite.<start>` and `cell-readback.<start>` open as `cell-pending.<start>` does. The first adds `at_us`,
the reading of `CLOCK_MONOTONIC` behind the last read; the second `asked_wait_us`, the wait that its command was given,
and `waited_us`, the time from that reading to its
first read, and behind its rows `overwrite_ask`, the `ask` of the overwrite whose blocks the disk held as it began the
reads. Each holds a row for each extent under `extents`:

| Member | Value |
| --- | --- |
| `sequence`, `sha256`, `write` | in the overwrite record alone: the verified block's sequence number, its digest and the raw status of its write, `null` where none was made. The block is the stream's 64-byte word with the tag `verified`, eight bytes with no zero behind it |
| `range` | the extent as `[start, end)`, in bytes of the device |
| `read` | the raw status of the read, `null` where the overwrite's write ahead of it failed or the owner was deposed or its driver lost ahead of it |
| `equal` | `true` only where that read succeeded and every byte is the verified block's |
| `differs` | `null`, also behind a failed command, or the `offset` of the first other byte with the `tag`, the `session` and the `sequence` that its 64-byte word carries, all three `null` where that word starts with no tag. Three that are the verified block's own do not say which start wrote the word: a damaged byte elsewhere in it leaves them as they are |

### `successor` and the armed check

In the form `self` the successor is a restart: the former ends by `kill` or by the cell's interruption, and
`start` runs again on the same host. `successor` asks that tenure's disk for its fence and prints
`SUCCESSOR <record>`. It exits 1 with no line unless the fence holds a Preempt-and-Abort of the serving host's pair
that names that pair's key and succeeded, and the nearest Report ahead of it and the last Report behind it each
succeeded and show that pair alone holding: one row names its host or its key, that row holds, and no other row does.
A table of more rows than the owner's limits take, or with a row of a zero host identifier or of a key that the cache's
parser does not decode, shows no hold. Such a key has an epoch half or an incarnation half of 0 or of 32 one bits. The
printed reason names what is missing and the first command that did not succeed. It exits 1 with no line as
well, and asks for nothing, in three cases: the records show no earlier start of the cycle with an accepted open; a
start behind the last such one entered its tenure and left no open record; or the last such start left an end record
that reads clean, so nothing was taken over.

In the forms `foreign` and `refused` the successor is the second host's owner, and `successor` runs on that host behind
`successor_start`. That host issues its commands as its one fixed pair, and the former's pair comes from
`cell-successor.<start>`, as the carried records state it. `successor` prints `SUCCESSOR <record>` where the
fence holds a Preempt-and-Abort of the host's own pair that names the former's key and succeeded, the nearest Report ahead of
it shows the former's pair alone holding, and the last Report behind it shows its own pair alone holding with no
registration of the former left. The own pair was registered at the preempt: that nearest Report lists it, or a Register
between the two laid its key, one that states no listing. Between the two Reports each other command that changes a
reservation, but for the own Register, has a refusal of the device on record: behind another one that was granted, or
that may have been, the hold and the loss
that they show would not be this preempt's. A Report shows the former gone only where it is one that the cache's parser takes: of the
type Exclusive Access or of none, with no key under two hosts. Else `successor` exits 1 with no line, and the reason
names what is missing and the first
command that did not succeed. It is exit 1 as well where the record does not read, does not hold beside the start's open,
is of another start, states a played mark, states no pair of the former or states another pair than this host's as the
successor's. A second host that opened cold gets exit 1 with no line too, behind its fence: the disk has published
`cell-fence.<start>` by then, so `check` judges the cold open. Where no such record stands it exits 2: the
former's host took nothing over. `overwrite` and `readback` run on the second host as they run behind a restart.

A former that the preempt deposed ends by itself. Its stream ends with the first status that deposes it, its next Report
shows another pair holding and its tenure ends with a cause. The owner drains nothing behind that, so its driver's stop
reads unfinished and its end record reads failed: no clean end rests on such a former.

On this cell the restart binds behind the host's reboot, so no write of the former is on its way at the own
preempt. That reboot between the two starts is a condition that the cell supplies: the check does not read it. A
cycle of `self` shows the fence's commands in their order, and no end of a command by that preempt. Where
its `overwrite` and `readback` records hold every extent equal, it also shows that no pending byte stood in the four
named extents at those reads, the later of them no sooner behind the overwrite's time than the readback's asked wait,
`asked_wait_us`.

`cell-fence.<start>` opens as `cell-pending.<start>` does. Its other members:

| Member | Value |
| --- | --- |
| `commands` | the reservation commands that the driver took ahead of the tenure's first gate pass, and each whose submit unwound there, in order. Each has its `kind` (`report`, `register`, `acquire`, `preempt-and-abort` or `preempt-ended`), its `issuer`'s pair, the two keys of its payload as `current` and `next`, each `null` where the command takes none (a restart's own preempt names the issuer's key in both), its raw `status`, `null` while it has no terminal, and a `report`, `null` but for a Report that succeeded and whose bytes read: `generation`, `type`, and `rows` with `cntlid`, `holder`, `host_id` and `key` for each registrant |
| `serving` | the count of the Reports read behind that gate pass, up to the ask that the record answers. One whose bytes do not read, or whose table shows more rows than the owner's limits take, a zero host identifier or a key that the cache's parser does not decode, counts here and is no `lost` |
| `lost` | `null`, or the first of those, up to that ask, that did not show the own pair alone holding, as `report`, with the reading of `CLOCK_MONOTONIC` there as `at_us`, `null` where the clock gave none |

The crash exercise's `check` (`gated::crash::check`) judges a cycle of a takeover. The word it is given must be
the form of the start that it judges: another word exits 2. With no word it judges by the standing rules, so each
start of the cycle that entered a tenure must be one of no form: it exits 2 over another cycle, also where the judged
start's own form record is lost and an earlier start's stands. In the arm `event` it judges a cycle of `foreign` or
`refused` on the second host alone, by the rules of
[The boundary and the check of the two forms](#the-boundary-and-the-check-of-the-two-forms); the rules for that arm in
this section are those of `self`. `gated::commands::check` exits 2 where the word is set and over a cycle of any form, which it
looks for behind its choice of the open. None of these exits publishes a report. The cell's own `check`, outside this
module, exits 2 over a cycle in which a start left the record of a form or one of the recording disk's five, and
publishes nothing. So the report
`cell-check.<start>` of an armed cycle is the crash exercise's, with its member `takeover`.

The standing rules judge the keys. Behind them, in the arm `event`:

- no fence record of the judged start that `successor` would print, no pending record of the start that it took over
  whose `together` reads `true`, or a record that is no evidence: exit 1 with no `RESULT`. A stream that never had an
  accepted write out on each named extent together leaves a closing record as well, and such a record is not that
  prerequisite. Neither is one whose `ended` states no write out and no terminal whose status deposes the owner:
  where `outstanding` is 0 and each terminal landed or failed with another status, no write of the former was on its
  way at the stream's end, as behind a former that ran `pending` and then `overwrite`. A record whose `ended` is
  `null` counts, and so does one whose stream a preempt ended, which states a terminal that deposes. A record is no
  evidence where it does not read or lacks a member, where it is of another
  session than its start's accepted open, where its `started` is not the digest of the start record that stands at its
  ordinal or that start record does not read, where it does not state the four named extents, and where it leaves its
  name behind the check's listing. No member has a default, so a cycle whose records two builds wrote is run again. A
  verdict `check:1` or `check:2` is a finding of wrong bytes: it stands ahead of that and is printed.
- a judged start that left no readback record of its own gives no pass: exit 1 with no `RESULT`, where no extent of a
  record differs. The check is a result only behind `readback`: the standing rules alone show no read of the named
  extents. The rule on `overwrite_ask` below holds that record to its overwrite, so the two ask for both steps.
- a readback record of any start whose `waited_us` is below its `asked_wait_us` gives no pass: exit 1 with no `RESULT`,
  where no extent of a record differs.
- a readback record of any start gives no pass in the same way where no overwrite record of that start and tenure stands
  under the `ask` that its `overwrite_ask` names. Behind a further `overwrite`, a further `readback` mends the cycle
  only while that start serves: a readback of an ended start whose overwrite record was replaced withholds every later
  check of the cycle.
- an overwrite record with an unequal extent fails a verdict that holds as `check:overwrite`, and a readback
  record with one as `check:readback`, also beside another record of the two kinds that is no evidence. The records of
  every start up to the judged one count, so a later start
  does not clear an earlier finding. A failed command leaves an extent unequal too. An extent whose command was never
  tried is none of these: where a record holds one and no extent failed, the verdict is withheld with exit 1 and no
  `RESULT`. Where no such record stands and no rule above withholds, the standing verdict is the result.

In the arm `control` the cycle is one tenure with no successor, in any form. A check of the event `successor` in the forms
`foreign` and `refused`, and one of any event over a start that took the volume over from the other host, is held to the
rules of its section below in this arm too, but for rule 6, and no verdict of it
holds: the standing
rules ask the former for nothing under that word. For each other cycle the check adds one of these rules there,
that on an unequal extent: an overwrite record with one fails a verdict that holds as `check:overwrite`, and a readback
record with one as `check:readback`. A failed command leaves an extent unequal there too, so a control cycle whose
overwrite or readback command failed fails by this rule. The other rules stay with `event`: in `control` the check asks
no fence record, no pending record, no readback record, no asked wait and no named overwrite, and a record that is no evidence counts for nothing in the
verdict. The check takes its arm from `KESTRIKE_CELL_ARM` and holds that word to no start of the cycle: a cycle with a
restart that is checked under `control` is judged by the standing rules and this one rule, and the report states the
arm that judged it. In both arms the check's one report,
`cell-check.<start>`, holds `takeover`: the `form`; the judged start's `fence`, or `null`; and the lists
`pending`, `overwrite` and `readback` of every start's record up to the judged one, each `null` where a record of
the kind was refused.

### `late`

In the form `refused` the former's disk tries the named extents once more as its tenure hands the driver back. It does so
only behind a Report that listed no registration of its own pair, one that the cache's parser takes. It writes one block
to each extent, and behind the wait for the four it reads each extent whose write ended inside that wait. The word of such
a block is the stream's with the tag `late` and four
zero bytes. The disk waits one second for the terminals of the writes and one more for those of the reads, then the rig
stops the driver. A terminal counts where the clock's reading behind the pick that brought it is inside its wait. A
former that a status deposed ahead of any such Report tries nothing and leaves no record, and one whose records its
worker could not confirm sends nothing. The second host's disk tries nothing in either form, whatever its Reports list:
its named extents hold the blocks that it verified.

`late` runs on the former's host behind the second host's open. It asks the disk for nothing: it waits for
`cell-late.<start>` inside `KESTRIKE_CELL_LIMIT_S` and prints `LATE <record>`. It exits 1 with no line where no record
comes, where its Report lists a registration of this host's pair or has no time, where that Report shows no other pair
holding, also beside a command that the device took, where a write or a read of an extent is
absent, was not sent, was submitted ahead of that Report or has no terminal inside the limit, where a status is another
than a reservation's refusal, and where the record is of
another session, start record or extent or states a read submitted ahead of a write or of an extent whose write has no
terminal. A record that states another wait than the disk's one second is exit 1 with no line too. A record that stands only behind
the limit is none. A printed record can still be gone after a power cut, as at `pending`. Behind a Report that shows
another pair holding, a write or a read that the device accepted, whole or in part, is exit 1 with the
line, whatever became of the others, where the record is sound: the times of its four writes in the order of the extents
and then of its reads do not run back. The registration was gone and the device still took its command. Where the Report
still lists the former, the reason on the error stream names that alone, and the record states the command. A reservation's
refusal is the generic status 0x83 of the device or the kernel's error for it (`EBADE`). An abort, a medium's error and
another error of the kernel do not say that the holder kept the command off, and each status stands in the record. In the forms `self` and `foreign` a former tries nothing behind its
tenure, and `late` prints `LATE none` with exit 0. An entry at the name `cell-late.<start>` contradicts such a form, and
the command exits 1 with no line. It exits 2 where `pending` does, and in the form `refused` on the
second host, whose start left a `cell-successor.<start>`.

`cell-late.<start>` opens as `cell-pending.<start>` does, with the `ask` of the last ask that the disk took. Its other
members:

| Member | Value |
| --- | --- |
| `gone` | the first Report behind the gate pass that listed no registration of the own pair, as `lost` of `cell-fence.<start>` states one |
| `limit_us` | how long the disk waited for the terminals of the writes, and again for those of the reads |
| `extents` | for each named extent its `range`, its `write` and its `read`, each `null` where the driver took none. A driver that was asked for its stop, that is lost or that still held a write of the stream was given none, and an extent whose write did not end inside its wait was given no read. A command has `submitted_us`, the reading of `CLOCK_MONOTONIC` ahead of its submit, and `terminal`: the raw `status` with its generic `code`, `null` for a status of another type, or the word `none` where no terminal came inside the limit |

### The boundary and the check of the two forms

In the forms `foreign` and `refused` no detach stands behind the takeover and the former is on the other host. So the
former's host records a boundary of a form of its own, and the second host's `check` reads it beside the fence that the
device granted there.

The order of the cycle comes from two things and from no clock: the device's Reports in the second host's fence record,
and the length of the former's ledger as `cell-pending.<start>` states it under `ledger`. The second host starts behind
the line `PENDING`, so each row inside that length was acknowledged ahead of the preempt. Each row behind it counts as
one behind the boundary.

**`mark`**, on the former's host behind the second host's `readback`, takes `KESTRIKE_CELL_TAKEOVER` as the start was
given it, `KESTRIKE_CELL_FORMER` and `KESTRIKE_CELL_SUCCESSOR`. It exits 2 for one of the four words of a detach, for
`self` and for another form than the start's; and with no takeover's word it exits 2 over an armed start. It waits for
the former's end record inside `KESTRIKE_CELL_LIMIT_S`, and then looks whether an owner listens. Where no end comes it
goes on and states what it finds. It exits 1 and leaves no record where one of these holds, and nothing that it leaves
refuses a later `mark`: one that ran ahead of the stream's end is asked again behind it.

- the pending record does not stand, is no evidence of the start, states no whole listing of the store or no one reading
  of the ledger, states no end of its stream, as ahead of the preempt, or states no four writes out together;
- the stream ended with every write landed, or failed with a status that deposes nobody: no write was on its way at the
  preempt;
- the pending record counts a write with no terminal and no end of the start is on record. The disk states the stream's end
  once more behind the last terminal, and the boundary names that record by its digest. Where that end never comes, the
  cycle is no result, and its ledger stays for the caller to read;
- in the form `refused`, the late record does not stand, is no late attempt, names an earlier ask than the pending record, or
  states a command that the device accepted. That command stays the finding of `late`;
- in the form `foreign`, an entry stands under the late record's name: that form's disk tries nothing late;
- an entry stands under the name of the former's end record and is none of that start, or names another launch than the
  start's open record. An end that names no launch is taken by its number;
- the pending record is of a further stream of its tenure. A `pending` behind an `overwrite` begins one with a reading of
  its own, and the second host's start waited on the first one's line;
- the ledger does not open with the reading that the pending record states, or holds inside it no key whose last row is
  a fill, for which `probe` could ask.

It decides the rules on the start itself ahead of its wait. A start that began behind the wait is exit 2, also one that
repeats the number behind a `wipe`. So is a ledger with bytes behind its last line feed: the act of that row may have
been acknowledged. `mark` and `probe` read the ledger under its lock and write nothing there. They leave those bytes as
they stand and give no result over them, a second time too.

**`probe`** runs behind it as [probe](#probe) says, under the same word, and exits 2 under another. It exits 2 with nothing
asked as well where the boundary record is of another cycle or start than the last one, and where the ledger does not open
with what `mark` read. It reads the ledger once more and writes that
reading into the record, so a copy of the ledger that was taken ahead of it does not fit. A second `mark` and a second
`probe` exit 2. An owner that listened as it began and that left an ask without a reply, or whose channel ended ahead of
the first, is `unanswered`, whatever a later look finds, and so is the record that stands while it asks. A boundary with
no end on record has `probe` read the end record. Where an entry under that name is none of that start or does not read,
`probe` keeps the replies, states no end and exits 1.

`cell-boundary.<start>` of these forms is one line of JSON:

| Member | Value |
| --- | --- |
| `form` | the takeover's word of the former's start, `foreign` or `refused` |
| `excluded_by`, `store` | `preempt` and `carried` |
| `former` | `cell` and `session` as in the record of [mark](#mark), with `ordinal` and `started`: the start's number and the SHA-256 of its start record, with `launch`: the launch that the start's open record states, a member that is absent where that record states none, and with `stream`: the SHA-256 of its pending record as `mark` read it |
| `run`, `cycle`, `successor`, `replies`, `silent` | as in that record |
| `invalidated` | the invalidations inside `pending` alone. A later one is a row behind the boundary, and a record that lists it is exit 2 |
| `listened` | whether an owner listened at the former's socket behind `mark`'s wait |
| `pending` | `bytes` and `sha256` of the ledger as the pending record states them |
| `last_seq`, `last_acknowledged` | the last row inside `pending`, its key, and the ledger file's modification time as `at`, which no rule reads |
| `ledger` | null until `probe`, and then `bytes` and `sha256` of the ledger as `probe` closed it |
| `former_end` | `cause` and `at` of the former's end record, null until one is known. No rule reads `at` |
| `limits` | `store-carried`, `one-store-writer`, `no-invalidation-asked`, `no-write-ruled-out`, `ended-former-unasked`, `mark-made`, `no-detach` and `no-common-clock`: the first five as in that record; the exercise made the mark that the takeover started from; the former stayed attached; and no time of the one host is compared with a time of the other |

The record says nothing of the preempt itself: it states what the former's host knows. A record that holds a member or a
limit of the other form is refused by that name.

**`check`** is the crash exercise's, on the second host, under the takeover's word and the event `successor`, with
`KESTRIKE_CELL_PEER_OPEN`, `KESTRIKE_CELL_PEER_LEDGER` and `KESTRIKE_CELL_BOUNDARY`, as
[fill and check on the successor](#fill-and-check-on-the-successor) says. The usage text that the command prints
describes the record of a detach under `KESTRIKE_CELL_BOUNDARY` and sends the reader of this one here: for a record whose
`excluded_by` is `preempt` the rules of this section hold, and where the two differ, on the causes of a former's end and
on a former with none among them, this section is right. The check reads the former's pending record too, as
that stands once the stream's end is on file: the caller takes its copy behind `mark` and lays it beside the peer's open
record under its own name, `cell-pending.<start>`. No `fill` runs on the second host ahead of this `check`. Each "no
result" below is exit 1 with no `RESULT` and with the reason on the error stream. Another event gives no result. With no
pattern record of the second host the check then meets the standing rule on that record first and exits 2 by it; with one
it exits 1 and names the event. It may have refilled the cache by then, so no later check of that cycle counts. The arm is
`event`. Under `control` rule 6 is not asked, so `check:6` and `check:6-silent` are not told; the other findings below are,
and each other cycle gives no result with that arm named.

The check reads the boundary record once: the standing rules, the rules here and the report rest on that reading. It
reads the peer's ledger for each of the two sets of rules and holds both reads to the one digest that the record states.
The caller holds the copies still from the copy to the end of `check` all the same: the peer's open record is read for the
standing rules and once more for the start that it names. One that does not read for the standing rules is exit 2
ahead of any connection. One that does not read for the rules here gives no result, but for a finding of the standing
rules on what they had read.

The rows stand in the order in which they are told. The two that exit 2 decide ahead of any connection and publish no
report.

| The records | `check` |
| --- | --- |
| the boundary's `form` is not that of the judged start, or its `excluded_by` is `listing` | exit 2 |
| the peer's ledger does not open with the bytes of `pending`, `last_seq` is not the last row inside them, or the whole file is not the one of `ledger` | exit 2 |
| the fence record shows no takeover by this host: no Preempt-and-Abort that names the former's key and succeeded, between a Report that shows the former alone holding and one that shows nothing of it left, or another command there that can change the reservation and has no refusal on record, one with no terminal among them. The way in which this host opened is no part of that | no result. The reason names the first command that did not succeed, or the other command. No row below is asked, but `check:1` and `check:2` stand ahead of it |
| the boundary's former is another start than the one that the second host's `cell-successor.<start>`, the peer's open record or the pending record names, by its host, its session, its ordinal, its start record or, where the boundary and the open record are held to one another, its launch | `check:former`, in the place of each finding below. A failure under `check:3` with no key missed, as of a second host that opened cold, is that host's own and stays |
| the ledger holds a row behind `pending`, or the replies hold an acknowledged fill, a hit or a mismatched get | `check:6` |
| a key whose last row inside `pending` is a fill answers no hit | `check:missed-fill` |
| the former gave fewer than two replies, and its end states a cause that is no loss of its registration | `check:6-silent` |
| an extent of an `overwrite` or `readback` record failed | `check:overwrite` or `check:readback`, as in the form `self`, and no result where none failed and a command was never tried, or a whole read states no other byte and is not equal |
| the former gave fewer than two replies, and its silence decides nothing: the boundary states no end of it, one with no cause or one behind a requested stop; or its end is one of the two below, and it had left an ask of `probe` unanswered, had given one reply or still listened when `mark` looked | no result, with the case named. A stop ends any tenure, an owner that still runs can still answer, and the other three can befall a former that the preempt deposed a moment later |
| the pending record does not read, contradicts itself, is one of another run or cycle or another one than `mark` read, states no whole listing, states another reading of the ledger than `pending`, or states no end; or its stream ended with no write out and no status that deposes | no result: nothing shows that the preempt met the stream. A record contradicts itself also where more than four writes met a status that deposes or have no terminal: the stream submits nothing behind the first such status |
| the pending record names other extents than the `overwrite` and `readback` records | no result |
| the former's ledger holds no fill inside `pending`, or the excused key missed | no result: no fill of the former is shown |
| a pending record of the second host's own does not read, or states no store or no ledger | no result. That host need not have left one |
| the second host's ledger names a key that the former had filled, as behind a `fill` there ahead of this check, or its pattern record stands | no result, and the reason names the key or the record: the value of that `fill` can stand in the place of the former's |
| no readback record of the judged start, an early one, or one with no overwrite of its own | no result, as in the form `self` |

Rule 1 of the standing check reads the whole ledger of the former, with the rows behind the boundary. An intact hit at the
latest version that the ledger gives a key passes it, also where the former filled that version behind the boundary: the
late row is told then, as `check:6` behind a fence that shows the takeover, and with no such fence the cycle is no result.
A hit of such a key at the version that the former had invalidated reads `check:1`, and so does a hit of other bytes.
`check:1` is told ahead of the late rows and also beside a fence that shows no takeover.

**The two causes of a deposed former.** Each stands alone or with `: ` and one kind of a controller event behind it. A
cause with a requested stop is none, and decides nothing.

- `Exit::Retire(Target { generation: ShardGeneration(<g>), owner: Host(1), attempts: <a> })`, with the generation and the
  attempts of the former's own session. The former's Report showed a holder that its own records do not name, and it
  asked for the volume to be retired. The numbers of another tenure make it none.
- `Exit::Rerun(Withdrawn)`, where the pending record holds a write that ended with a conflict or a preempt's abort. A
  command of the former's cache met the device's refusal ahead of that Report. This exit is also the one of a withdrawn
  store client, which would leave no refused write in the stream: beside a stream that ended whole with none it is
  `check:6-silent`. In a cycle that ran by its steps `mark` refuses that stream ahead of any `check`, so this word is for
  records that another hand laid. Beside a pending record that was not carried, does not read, states no end of the stream or is of
  another run or cycle, and beside a write with no terminal and none refused, this cause is undecided: it is no finding,
  and the cycle is no result.

**Findings stand ahead of a refusal.** Behind a fence that shows the takeover, a failure of any row is told also where a
later row would withhold a pass. The report then states that reason under `refused`, but for an extent that was never
tried or whose read was not compared, which it states in that extent's record alone. Otherwise an acknowledgment of the
former behind the boundary would go untold in a cycle whose readback began early. That holds behind a crash judge that
gave a verdict: behind one that refused, as over a `cell-reuse.<start>` that does not read, the cycle is no result and
says why. An acknowledgment behind the boundary is told as `check:6` beside a missed fill too: a late invalidation of a
filled key gives both. So `check:6` leaves open whether a fill was lost as well. `check:missed-fill` says that a
fill which the former acknowledged inside the boundary was lost, and that no act behind it is on record.

`check:6` is also the code of the standing rule's other failures, those on the order of the sessions and the versions, so
its reader looks for the row or the reply. A row behind the boundary shows an act behind the reading of `pending`, and a
`fill` or `reuse` that ran ahead of the preempt gives one too. A reply to `probe` is the one ground that the order of the
steps places behind the preempt. The standing rule stops at a silent former ahead of the order of the sessions, so the
rules here ask for that order where the silence decides nothing: a row of the former under its successor's session, or one
of the second host under no later session than the former's, is `check:6` and no withheld pass.

**An excused key.** The standing rules excuse the key of the first act of the pattern that the former's ledger lacks,
since that act can have taken effect with no acknowledgment. The check names it under `excused` of `inherited`. Its miss
shows neither a lost fill nor a kept one, wherever the key stands, and the cycle is no result. Each other miss of a filled
key is a finding. No key rests on a named extent.

**What the preempt met.** Behind a fence that shows the takeover `RESULT` holds `at_preempt`, and the report states it
under `takeover` behind every fence, with the carried
records as `boundary` and `former_pending`. The word is read from the pending record alone, so it stands beside a finding
and a withheld verdict as well and is absent or null where that record does not read. It has the meaning below in a pass.
It is told and judges nothing:

| Word | What the pending record shows |
| --- | --- |
| `aborted` | a write of the stream ended with the status that a Preempt-and-Abort gives a command that it ends (generic 0x1b): it was on its way at the preempt |
| `outstanding` | fewer than four writes of the stream landed or failed with a status that deposes nobody. Four were out when `pending` printed its line, so one of those had no terminal on record at the preempt, and no more: the device can have ended a write whose terminal the disk did not take |
| `not-shown` | neither. The stream ended and met the preempt as far as its record tells: it does not show a write that was on its way there, and beside one write with no terminal alone it can have ended ahead of the preempt, as the first point of the list below says |

The record of `pending`'s line states no count of the stream's ends, so the count behind `outstanding` is the closing
record's, of the whole stream. It is no lower than the count since the line, so the word holds where it stands. A stream
that refilled its extents four times ahead of the preempt never gets it, and on a volume that is nearly every one: there
a write on its way shows as `aborted` or not at all. A conflict shows a refused write and does not show that the write
was on its way. A cycle of `not-shown` is not cited for one that was.

A pass says this: behind the fence that the device granted, no acknowledgment of the former stands in the ledger, and an
ask of the former got none. The order comes from the exercise's own steps and from the device's Reports: no time of the
two hosts is compared. The exercise made the mark with no detach, so the cycle shows what the device answers to a
preemption of a live registrant's key and nothing of the takeover's fence.

No run on the io2 cell takes over on a second host from an owner that a crash ended at a held instant: in the forms `foreign` and `refused` the former owner is alive and answers at the preempt, and in the form `self` the former ends by a kill or by the cell's interruption and the restart runs on the same host behind that host's reboot. No run on the cell fences twice in a row. A takeover behind a kill of the owner with a device write outstanding is exercised by the simulated takeover histories alone, over the simulated device and the simulated store; their result is a simulation result and no result of a real device.

The commands of the second host refuse a held instant among their own words
([The takeover's word](#the-takeovers-word)) and read no instant of the former's. That the former of a counted cycle was
armed with none is the caller's to check.

It leaves these open:

- No record orders the end of the former's stream against the preempt. In the form `foreign` a stream whose writes landed,
  but for one with no terminal, passes beside a former that asked for its volume to be retired: its disk leaves such a
  write where its wait at the hand-back ends too.
- The three listings of the former's store and the provider's two listings of the attachments stay the caller's to
  compare.
- The check reads no late record. `mark` holds the form `refused` to it on the former's host.
- Neither cause of the former's end shows a preempt by itself. The first is the owner's word for each request to retire
  its volume, a recorded modification of the volume among them. Beside the fence and the stream's end each stands for the
  loss of the registration.
- A pass by the former's end shows no former owner that lives on behind the preempt. One that answers `probe` shows that.
- The end of a former that answered `probe` twice is the caller's to read from `cell-end.<start>`: the check passes by the
  two replies and asks for no end, and a cycle whose former left none is no result.
- No write that the former acknowledged without a row of its ledger is told. `fill` writes a row behind each
  acknowledgment, and the exercise runs none behind `pending`.
- The successor's record names the former by its host and its session and not by its start record. A whole set of the
  former's files that an earlier launch of the same run, cycle, number and session left agrees with itself and is not
  told: a run's name is used once.
- `mark` and `probe` wait on no entry that takes the place of a directory above the state directory. The crash check opens
  those directories by its own hold, which can wait on a FIFO there and then reach no verdict: the caller holds that path
  still too.

## The clock's word

| Variable | Value |
| --- | --- |
| `KESTRIKE_CELL_CLOCK` | unset, or `scripted`: the owner's volume reads the cases' clock, which reports each reading trusted, under the sizing's clock contract. `segment`: the owner opens the shipped clock provider over the clock segment (`/run/kestrike-clock/shm0` on AArch64, `/var/run/clockbound/shm0` elsewhere) and `/dev/vmclock0` with the soak's arguments (smeared UTC, 4 read attempts, a bracket of 1 ms), and its volume takes the soak's clock contract (10 ms, 200 ppm). Another word, an empty one included, exits 2 at the `start` and at the owner ahead of every write, with the gated module's text of the word ahead of the cell's usage text. |

The `start` and the owner read the word. `start` hands its owner's unit the word `segment` and no other, and
the unit unsets the variable where `start` hands it none. `fill`, `stop` and `check` read no word: they take
the provider from the open record. A cycle sets the word on both of its starts.

A state directory's volume is written under one provider. Under `segment` the owner lodges `cell-clock`, one
line, in the state directory ahead of its tenure, and the entry stands until a `wipe`. The `start` and the
owner exit 2:

- under `segment`, over a state directory that holds no `cell-clock` and in which an earlier start entered a
  tenure or the soak store's directory stands: an owner under the scripted clock wrote that volume;
- under `scripted`, over a state directory that holds `cell-clock`;
- under either word, over an entry at that name that does not read or holds other bytes.

The returned owner's cases `returned_start` and `returned_owner` read no clock word and run under the scripted
clock, so they exit 2 over a state directory that holds `cell-clock`.

Under `segment` a provider whose segment or marker device does not open ends the tenure with a refused open
of the reason code `clock-provider`, ahead of every store and device write. The owner builds no other clock
in its place. The bounded-clock daemon therefore runs ahead of the first `start`.

Under `segment` the open record holds two members more, and under `scripted` it holds neither:

- `clock`, an object of `provider` (`segment`), `reading` (`trusted`, `untrusted` or `unread`) and `reason`
  (the reader's cause beside `untrusted`, as `UnorderedWriter`, else null). It is the volume's report of the
  provider's last reading at the turn that submits the record, which behind a warm load is that load's
  sample. A cold open that took no reading and a refused open state `unread`; a refused open's reason code
  holds the load's own refusal.
- `load`, null beside a cold or refused open and, beside a warm open, an object of `installed` and `omitted`,
  the counts of the warm load's report, and `cause` and `reason`, that report's refusal class and clock
  reason, each null where the report holds none.

`fill` and `check` exit 2 for an open record that names `segment` over a state directory with no
`cell-clock`, and for one that names no provider over a state directory that holds it.

The `check` takes from the record what the reader said, and under `segment` its `RESULT` and its report carry
the record's `clock` and `load` members whole.

- Behind a warm open whose reading is `untrusted`, the cache holds no entry of an earlier process. The `check`
  reads each key, writes again each key that missed and whose last ledger line is a fill of another session
  than the open's, and reads those keys again. The key of the pattern's first unwritten act takes no refill:
  where that act is an invalidation, the owner rightly refuses the covered version. Rule 3 then asks that
  `load` states `installed` 0 and a null `cause`; behind a clean stop, that `omitted` is at least the count
  of keys whose last line below the open's session is a fill of the session 2 below it, the tenure the clean
  stop ended; that each key whose last ledger line is a fill has that line under the open's session and
  answers a hit; and that every other key answers no hit. Behind a crash `omitted` is printed and not bounded.
  A hit of an earlier session's entry, a refill that misses, and a miss of a fill that the open itself
  acknowledged all read `check:3`; a hit of a version that an acknowledged invalidation covers reads
  `check:2`, as under every open. A refill that the owner does not acknowledge ends the check with exit 1 and
  no `RESULT`.
- Behind a warm open whose reading is `trusted` and whose `omitted` is above 0, the `check` exits 1 with no
  `RESULT`, ahead of its first request, and says that entries were saved without a deadline: a trusted
  reading at the restart does not make an earlier entry's deadline portable. Where `omitted` is 0, rule 3
  stands as the cell's usage text states it.

A check that ends with no `RESULT` ends the cycle's evidence: a refill can stand whose ledger line does not.
A run counts as one through the shipped reader with the daemon at work only where the record's reason is
`UnorderedWriter` or its reading is `trusted`.

## The capture ceiling's word

| Variable | Value |
| --- | --- |
| `KESTRIKE_CELL_CEILING` | unset: the tenure's capture policy has the time ceiling of 1 ms, or at the point `checkpoint-write` or `checkpoint-landed` the one that [The point of a crash exercise's kill](#the-point-of-a-crash-exercises-kill) states. `plan`: it has the ceiling that the product's plan gives an owner's start, 60 seconds. Another value, an empty one included, exits 2 at the `start` and at the owner, ahead of the launch and of every write. `plan` for a tenure that arms its hold at either of those two points exits 2 as well: at the `start` ahead of the launch and of every write, and at the owner ahead of its lock, its tenure record and its first device step, where the owner of a single-host kind has written its `cell-process.<ordinal>`. The cycle's later start names the same point, arms nothing and takes the word. |

Each start reads the word for its own tenure and hands it to its owner's unit; the unit of every other start
unsets the name. An order can set it on the start whose tenure is interrupted alone, or on both starts of a
cycle. `returned_start` and `returned_owner` read no such word and keep 1 ms. The ceiling is the capture policy's
time trigger alone: a pass that the journal's bound asks for still starts ahead of it.

Under 1 ms a tenure captures between the acts of a `fill`, so its last checkpoint can hold most of them and the
restart replays the few behind it. Under `plan` the time trigger asks for no capture between the one at the
tenure's open, which holds no act, and 60 seconds behind it: where the journal's bound asked for none either, a
restart behind a kill inside that time takes each act it recovers from the journal's replay.

**What a start waits for.** The owner opens its channel, and the ready record stands, behind its tenure's first
committed Publish and the write of its open record. A tenure that opens cold owes that Publish from its open,
under either ceiling; where the pass that served it staged a write of a checkpoint unit and ended with no
committed Publish, the retry is due one ceiling behind that pass's start. A restart that opens warm owes none for
its open alone, and its first pass is due about one ceiling behind its open unless something asks for it earlier.
It is due at the open where the journal that the store records behind the named checkpoint's cut, whichever tenure
reserved it, is longer than the margin of the restart's bounds, 32 blocks, or 128 under the record `cell-cut`,
since that history takes room from the bound of the restart's own journal. A tenure asks for one step, 64 blocks,
or 256 under `cell-cut`, when it opens its journal, so as a rule the first pass of a restart behind it is due at
its open under either ceiling. A load that left entries out or met damage, and a chain of suffixes that takes no
further one, can ask for the pass at the open too. On the simulated rig the first Publish of a restart behind such
a journal stood about two view periods, 50 ms each, behind its start. Where nothing asks for it earlier, the first
pass of a restart under `plan` waits 60 seconds: behind a first tenure that was ended ahead of its journal's
opening, for one. This wait is read from the code, and no case runs it. `KESTRIKE_CELL_LIMIT_S` has to hold it
beside the open.

**What the start's record states.** `ceiling_ns` is the ceiling the tenure ran under, in nanoseconds: 60000000000
under `plan`, a sixteenth of `KESTRIKE_CELL_LIMIT_S` for a tenure that arms its hold at `checkpoint-write` or
`checkpoint-landed`, and 1000000 for every other. The `cause` of `first_publish` follows `checkpoint_named` and
names no trigger: a start whose store named a checkpoint states `time-ceiling`, also where its first pass was due
at its open, and one whose store named none states `cold-open`. `recovery` is null ahead of the first Publish,
beside a cold open or one refused ahead of its warm load, and on a start that is no restart of its own host's
owner, the start of a successor on another host among them. Behind a restart's warm load it is an object of three
counts, which an open that is refused behind that load can keep:

- `installed`, the entries that the warm load installed;
- `omitted`, the entries that its conversion left out for want of a stored deadline or for the coverage that the
  store holds, as the cache's recovery report counts them. A coverage page can land ahead of the INVALIDATED, so
  an entry can count whose invalidation no client was told of. An entry left out for its permanent expiry alone
  is not in the count;
- `replayed`, the records that the recovery had to replay: each fill, refill, removal and eviction in the journal
  behind the named checkpoint's cut whose record decodes whole ahead of its suffix's first hole.

The owner counts `replayed` itself, from the journal blocks that the recovery's own reads returned, since the
cache's report holds no such count; it adds no read and no command. A warm restart that it cannot count ends with
the fault `replayed records`. The count takes nothing from the replay, so it does not show that the replay applied
a record: `installed` and `omitted` are the load's results. It is a total over every suffix and names no act.
Where the load took the checkpoint of the interrupted tenure's first Publish, every act was owed ahead of the kill
and the journal holds one record for each act and no other, the count equals the acts, and a smaller one is a
failed expectation of the recovery or of the count. Where one of these does not stand, a later checkpoint or the
journal's unflushed tail can lower the count, and the count alone does not tell which.

Under the scripted clock, and under `segment` with an untrusted reading, a `check` that passes does not show that
the replay applied a removal. An invalidation is acknowledged behind the store's write of its coverage entry, so
an entry that stays live for a dropped removal is left out at the conversion and answers a miss. `omitted` at 0
shows that the replay applied a removal only where the removal stands in the replayed suffix and its entry, with a
stored deadline, would reach the conversion without it. A later entry on the removed one's key supersedes it ahead
of the conversion and hides a dropped removal. A later entry under another key that takes its slot or its units
hides one only where it stands in a later suffix than the removed entry, or the removed entry is the checkpoint's.
Where both stand in one suffix the replay withholds both, the warm install refuses the load, and the restart opens
no warm tenure and states no `recovery` object. Under `segment` with a trusted reading
the `check` gives no `RESULT` where `omitted` is above 0 ([The clock's word](#the-clocks-word)).

## The writes record

`cell-writes` stands in the state directory, on a local filesystem whose data sync makes an append durable, whose
directory sync makes a new entry durable and whose cut leaves a prefix of an unsynced append, over a disk that
honors a flush. The cycle's first tenure under an instant, the one that finds no `cell-writes`, creates it and
runs with the recording wrapper inside the cap of its driver. The cell's tenure records are the evidence of
which tenure is the cycle's first: a `start` and an owner that find no `cell-writes` begin it only where no
earlier start of the run and cycle entered a tenure. Where one did, the record that tenure began is lost, or
that tenure ended ahead of its record or ran under no instant; the tenure records do not tell these apart, a
record begun then would state the later tenure's writes alone, and `start` and the owner exit 2, as they do
beside a tenure record there that does not read or is of another run or cycle. A start entered a tenure
where its tenure record stands, and also where that record is gone and an entry still stands at its ordinal
under the name of one of these records that only its owner writes, each behind the tenure record:
`cell-open`, `cell-ready`, `cell-took`, `cell-end`, `cell-endings`, `cell-pending`, `cell-fence`,
`cell-overwrite`, `cell-readback`, `cell-late`, `cell-instant`, `cell-loaded`, `cell-successor`, `cell-returned`, `cell-gated`, the gated
owner's record of its last status, `cell-status`, or the fixture owner's `cell-hold`. Such an
entry counts by its presence alone, a cut or empty one as well, and its absence shows nothing. The cell's own
list for its admission of an owner holds the same seventeen. The cell's own readers count each of the seventeen
by its name: its admission of an owner, whose list the check of a return and the owner's judgment of a refused
open read as well; its search for the tenure ahead of a start, which `fill`, `check` and `reuse` read, as do
the verdict of the cell's held check (`verdict` of `cell/holds.rs`) and the gated check of a crash where it
lists the cycle's interrupted starts (`Interrupted::all` of `gated/crash.rs`); and its
refusal of a record above the last start. That refusal is read by `start` for its history; by each command
that reads the last start's open through `last_open` of `cell/commands.rs`, which are `fill`, `check` and
`reuse`, the gated steps `mark`, `refused` and `probe`, the takeover's commands `pending`,
`successor`, `overwrite`, `readback` and `late`, the gated check of a covered fill (`covered_as` of `gated/covered.rs`) and the gated check of a crash (`judged` of `gated/crash.rs`); by each command that ends
the cycle's units through `stop_exit` of `cell/units.rs`, which are `stop` and the gated `kill`; by the
gated `replace` step; and by the owner's entry (`entered` of `cell/commands.rs`), the first of the three
readers named below. The
admission counts an entry of any type at the name and follows no link. The search and the refusal list each
kind's names: a listing that holds a malformed name under the kind's prefix (one with no ordinal that is
neither a staging name nor a removal name of an open, ready or took record), or an entry at a record's name
that is no regular file, is refused, so they neither count such an entry nor read it as absent. The
reading holds a record's writer and the
starts between the writer and itself by the same records. Three more readers read these names. The
owner's entry reads the refusal of a record above its own start, under the owner lock and ahead of its
tenure record. The lookup of the start that a gated start stands behind, which a gated `start` reads
ahead of its launch and an owner ahead of its tenure, refuses an entry of an earlier start that holds no
`cell-open`, unless the accepted open of a later start answers it. It counts seven kinds so: `cell-endings`,
the fixture owner's `cell-hold`, and the recording disk's `cell-pending`, `cell-fence`, `cell-overwrite`,
`cell-readback` and `cell-late`. The writer of each leaves an entry only behind its start's accepted open and behind
that open's record, and the record the lookup would answer with is gone. The refusal names the entry of
the latest such start. The lookup lists these entries and then the open records. Where a start's open
record is missing and no entry of the seven stands for it, the lookup passes the start over, also where a
gated ready entry shows that its open was accepted; on such a directory an older start or none answers,
and the callers act on that answer: the stream check admits the start, the watch arms and the crash
commands see no interruption. A result from such a directory is no evidence of a predecessor, a stream or
a hold. A start that left a tenure,
took, loaded, successor, gated, status, end, returned or instant entry and no open is passed over: an owner can
leave each with no accepted open, or ahead of its open record. A ready entry is evidence that the open
was accepted, since a gated
owner writes it behind its accepted open alone, and not that a request was served. It is the lookup's
open point: the crash cases' fixture lays a ready record ahead of an open, and three of those cases hold
the lookup to pass it. And a successor's
restart refuses an entry at one of the names for a start between it and its takeover, as "The successor's
cases" states. A wipe begins a cycle. The
record is one more entry of the state
directory, inside the reserve the start confirms. The record covers that tenure alone: its header states the
start's ordinal and `started`, the SHA-256 of that start's own start record, which states the start's boot
and clock readings. The ordinal alone names no start: a start behind a wipe that left the record would draw
it again. A later tenure of the cycle finds the record, says so in one line and runs unrecorded, and it
runs only behind the reading of its own start: where no `cell-reading` of that start stands, its owner
exits 2 ahead of its first device command, as the section on the reading states. Under an
instant, a `cell-writes` of another run, cycle or instant, or one that opens with no header, is a refused input:
`start` and the owner exit 2. So do both beside a `cell-writes` whose header states a start that left no start
record or no tenure record of the cycle, or whose start record there is not, by its digest, the one the header
states: another start created the record. A `start` draws its own ordinal behind its words' reading, above every
start record that stands, so the start it holds the header to is an earlier one, and it compares no ordinal.
The owner is handed its ordinal and holds the header to it: it exits 2 beside a `cell-writes` that states its
own start or a later one, whatever records stand. A creation that fails leaves the open refused with the code
`writes`.

Each line is one JSON object, appended and synced at the point its row states:

| Line | Members | Appended and synced |
| --- | --- | --- |
| header | `record` (`cell-writes`), `form`, `run`, `cycle`, `ordinal`, `started` (the SHA-256 of the start record of the start that creates the record, as it stands at the creation; the owner begins no record where that start record does not read), `authority` (`gated`), `coverage` (`store`), `instant`, `piece` (4096) | at the record's creation; its line feed follows the sync of the file and of the directory |
| the regions of a hold's arming | `armed` with `instant` (the header's), `delta` and `payload`: the first byte of the delta region and the first byte of the payload under the layout the tenure's hold was armed by | once, where the tenure arms a hold: behind the header and ahead of the first attach's line. A tenure that arms no hold states none |
| a driver's attach | `attach` (the attach's number in the tenure, from 0), `facts` and `profile`. `facts` is null where the driver states no attach facts, else what the driver stated at the attach, whole: `serial`, `nsid`, `sector_size` and `capacity` (the identity the attach verified; the capacity in bytes), `identified` (the namespace the Identify data describe), `controller` and `namespace` (the two Identify structures of 4096 bytes, each as 8192 characters of lowercase hexadecimal), `namespace_max`, `boundary` and `command` (the transfer limits), `block_write` (`atomic` or `sealed`), `read_share` (`lent` or `kept`) and `kind` (`ebs`, `nvme` or `hdd`, the kind of the attach's acceptance record). A reader takes `facts` of the twelve members ahead of `kind` as the facts of an `ebs` device. `profile` is the summary of the persistence profile the cache derives from those facts, null where the driver states none or they support none: `sector` (the logical block's bytes), `unit` and `granularity` (blocks), `boundary` and `vendor_boundary` (each null, or `offset` and `period` in blocks) and `stripe` (the boundary in blocks at which the driver splits its commands; 0 for none). The line is about 16,700 bytes, under 2 per cent of the bound of a line | behind the attach, where the wrapper takes the driver, ahead of every line of that driver's |
| a write passed on | `write` (the write's number in the tenure, from 0), `attach` (the number of the attach whose driver passes the write on), `start` and `len` (bytes on the device), `sha256` (one digest for each piece of 4096 bytes; a last shorter piece has its own), `qualified` (whether the persistence profile of that attach qualifies the write's start and length, so that the write lands whole or not at all; false where the attach gives no profile) | ahead of the write's submission to the device |
| a refused write | `refused` (the write's number), `reason` (the driver's own name for the refusal, as `QueueFull`; a reader refuses a record that states another) | behind a submission the device refused |
| a write's completion handed to the cache | `completed` (the write's number), `status` (the device's status as it gave it: `{"nvme": n}` or `{"kernel": n}`), `ok` (whether that status is a whole transfer of the write's `len`) | ahead of the completion's hand-over |
| a read of the cache's that starts in the root area | `read` with `start` and `len` (bytes on the device) | ahead of the read's submission |
| a hold that stands | `held` with `instant`, `kept` (whether the write was kept from the device), `start` and `len` of the held write, and `status` (null for a kept write; for a landed one the status of its withheld completion, which states a whole transfer) | once the hold stands, ahead of the trip record; the record's last line |
| an arming that ended with no hold | `unheld` with `instant`, `start` and `len` of the write the hold had taken, and `why` | where the arming ends: ahead of the read at the hold where the tenure's layout is not the one the hold was armed by, the submit of an earlier write unwound in the driver, or an earlier write over the range is still with the driver; behind the read at the hold that the driver refused or the device failed, whose completion finds the driver lost, or whose trip record would pass the bytes its readers take; behind the refusal's line of a landed write the driver refused; ahead of the completion's line of a landed write whose completion states no whole transfer or finds the driver lost; at the driver's proven stop ahead of a landed write's completion; and at a later submit under a landed write's token, behind a submit that unwound |

A reader takes the record by these rules.

- An attach's line states the facts of one attach, and a reader takes no word of the record on what they
  give. It builds the attach's facts from the line through the cache's own constructors
  (`IdentifyRaw::from_record`, `IdentifySnapshot::new`), derives the persistence profile from them with
  `PersistenceProfile::derive`, and holds the line's `profile` to the summary of what it derived: a line
  whose summary is another, whose `attach` is not the next number, or whose `facts` are not of the table's
  form, a structure that is not whole among them, refuses the record. The reading repeats the summaries in
  its report, in their order, so that a reader of a cycle's report can hold the writes the reading compared
  whole against them and against the device's own report, which the exercise's `prepare` reads on the cell.
- A `write` line names its attach, and its `qualified` is derived again: a reader asks the profile it
  derived for that attach, with the cache's own rule (`PersistenceProfile::qualifies`), whether it qualifies
  the write's start and length, and refuses a record whose line states another answer, in either direction.
  Stated as qualified against the profile, a write would be compared as a unit that no profile states;
  stated as not qualified against it, a torn unit would pass piece by piece. A record does not replay
  either where a `write` line names no attach or an attach whose line does not stand ahead of it, or names
  an attach whose line states no facts: nothing derives that write's qualification. An attach whose driver
  stated no facts is no fault by itself, and facts that support no profile qualify no write. A `read` line,
  a `held` line and an `unheld` line stand behind an attach's line too: the wrapper states each at a
  command of one driver, behind that driver's attach, so a record that states one of them with no attach's
  line ahead of it does not replay. A record of the earlier form, whose attach's line stated a summary
  alone, states another `form` in its header and does not replay.
- A `refused` line stands just behind the line of the write it names: the wrapper states a refusal behind
  the driver's answer to the submit, with no line between. A refusal that names any other write refuses the
  record: taken, it would take out of the plan the pieces of a write the device may hold.
- The record states the tenure of its header's ordinal and no other: a reader judges that tenure's writes by it,
  and a record with no `write` line states that the tenure passed no write to the device.
- A last line without its line feed is an append the cut tore, and reads as absent: the write's submission or the
  completion's hand-over it would state did not happen. A torn `refused` line leaves its write reading as one
  with no recorded terminal, and a torn `read` line says nothing of its read. The wrapper appends no line of
  more than 1 MiB, so a last line without its line feed that is longer is no torn line of its own, and the
  record does not replay.
- The submission or hand-over of the last whole line may not have happened. One pick states a completion and
  hands it over for each completion in turn, ahead of the cache's reading of any, so the cache may have acted on
  none of the `completed` lines that end the record in a run.
- A `write` with neither a `completed` nor a `refused` line has no recorded terminal or refusal. Its line
  states an intention: the wrapper syncs it ahead of the call that passes the write on. Of that call's
  return the record states a refusal alone, in the write's `refused` line; a return that took the write has
  no line. So the record does not state that the device took the write, nor that the wrapper submitted
  it: the device may hold the write's bytes or not.
- A `completed` line whose `ok` is false states a write the device failed or cut short. For a write the
  profile does not qualify it says nothing of which of the write's bytes the device holds. For a qualified
  write the cache's landing rule, stated at the head of `crates/kestrike/src/storage/device/profile.rs`,
  covers an error status as it covers a crash and a reset: such a write leaves all old or all new bytes in
  its range, and the reading holds its pieces to both images.
- A `read` line states a submission, not that the device took the read. The gated attach starts the driver
  under the medium gate and makes no read of its own ahead of the cache, so each read of the cache's that
  starts in the root area has a line.
- A whole line that is no object of the table refuses the record. So does a line that is not the one text
  of its value, as one that states a member twice or holds a space the wrapper does not write; a `write`
  line whose number is not the next of the tenure's, whose range the device cannot take (the driver's own
  rule: a start on a unit, a length of whole sectors that is not nothing, an end that fits) or whose
  `sha256` is not one digest for each
  piece of its length; a `refused` line whose reason is no refusal of the driver's; and a second `completed`
  or `refused` line of one write, or one of a write the record does not state. So does a `completed` line
  whose `status`
  is none of the two forms, or whose `ok` is not what that status states for its write's `len`: the wrapper
  writes no such line, and a reader that took one by its `ok` would open or settle pieces against the
  device's own word.
- A hold's line is the record's last: the wrapper states nothing behind it and latches the record with it.
  So a whole line behind a whole `held` line refuses the record, and so do bytes with no line feed behind
  one, which are no torn append of the wrapper's. A `held` line that is itself cut reads as absent, as any
  torn last line does. A `held` line whose `status` is not null for a kept write, or no whole transfer
  of the write's `len` for a landed one, is no line of the record.
- A landed hold's line is taken only where the last `write` line the record states over a byte of the
  hold's range is of the hold's `start` and `len` and has neither a `completed` nor a `refused` line:
  that write is the one whose completion the hold withheld, and while the hold waits for that
  completion the wrapper passes on no later write over a byte of the range. A later write that shares
  a byte with the range at another start or length refuses the record, and one that only begins where
  the range ends, or ends where it begins, does not. The replay keeps the held write's digests, and a
  trip record whose `new` is not those digests is none the reading takes. A kept write has no line,
  and a kept hold is bound to no write's line. The form of the `held` line does not change by this.
- A record that arms a hold states the regions the hold was armed by, in an `armed` line that is its
  first behind the header: the first byte of the delta region and the first byte of the payload, under
  the header's instant. The record states them itself, bound to its tenure by its header, and no reader
  sizes them again from a later start's words. An `armed` line at another place, one that names another
  instant than the header, one whose `delta` or `payload` is no first byte of a unit and one whose
  `payload` lies below its `delta` refuse the
  record. A record whose last line is a `held` line and that states no `armed` line does not replay.
- A hold's write is the first its state names, and a record whose lines state otherwise does not replay:
  the held write lies elsewhere than its state names its write under the regions of the `armed` line,
  a segment's or a header's write below the `payload` byte or a suffix block that is not inside the
  delta region, from the `delta` byte to the `payload` byte; or
  a `held` line stands behind a write, stated ahead of the held write with a `completed` line, that the
  hold's state names ahead of the held one. The writes ahead are every `write` line of the record for a
  kept hold, and those ahead of the held write's line for a landed one. Only a write with a `completed`
  line, whole or failed, is one a driver took for sure: a write with a `refused` line counts for nothing,
  and a `write` line with no terminal refuses nothing. The rule is the wrapper's own selection rule,
  given the completed writes in the record's order under the regions of the `armed` line. An earlier
  write of the activation record's shape refuses a hold of `activation-write`, and an earlier write of
  a root slot's shape a hold of `root-slot-write`. Under `root-slot-landed` the root slots' writes of
  the held write's width ahead of the held one all start where the first of them did, and elsewhere
  than the held write: one at the held start, or two at two starts, refuse the hold, and a root slot's
  write of another width refuses nothing. An earlier payload write, one that starts at or past the
  `payload` byte, refuses a held segment, whether it starts below the held write or past it. An earlier
  payload write that starts below the payload write before it refuses a held header. An earlier write
  of one unit inside the delta region, from the `delta` byte to the `payload` byte, behind an earlier
  payload write refuses a held suffix block, at whatever start. An earlier write that the regions place
  in the checkpoint slots or the delta region refuses no held segment and no held header.
- A tenure has one arming. An `unheld` line states that it ended and that the tenure ran on with no hold,
  or, where its `why` is the reuse of the held write's token, that the record latched behind it;
  a reader judges nothing by it. Every other line behind it replays as it does elsewhere, and a torn last
  line behind it reads as absent. A `held` line and a second `unheld` line behind an `unheld` line refuse
  the record.

A line that cannot be appended and synced latches the record, which may then end in that line, whole or in part.
So does a line due on a record whose name no longer holds its file, alone and at the length its lines left: the
wrapper reads the name once ahead of each append, so a record moved, unlinked or resized behind a line takes no
further line. So does an unwind out of the wait for the read at the hold, as at a lost driver, with no line of its
own. The wrapper then refuses every later command ahead of the device, hands the cache no write's
completion and answers the driver's loss query as lost (the driver's loss word, which other threads read, is
the inner driver's own and does not carry the latch), and the tenure does not count as served: the owner ends 1. The read and
the device's refusal whose own line did not sync pass on without it. Where the latch withholds a completion the
open waits on, as the activation write's, the owner's table keeps that command, and the driver ends contained
with an unproven stop.

## The hold and the trip record

The recording wrapper of the cycle's first tenure arms one hold: the first write of the tenure that the
instant names. It tells the write by the regions of the tenure's layout and by the writes it stated ahead of
it:

| State | The held write | Withheld | Must read |
| --- | --- | --- | --- |
| `activation-write` | the write at the activation record's unit, unit 8 | the write | old |
| `root-slot-write` | the tenure's first write of a root slot's shape: one block of at most 16,384 bytes at byte 0, the first slot's, or at the byte of its own length, the other slot's | the write | old |
| `root-slot-landed` | the tenure's first write of that shape that starts elsewhere than the first one the driver took and matches its width: the other slot's | its completion | new |
| `segment-write`, `segment-landed` | the tenure's first payload write, which is a later segment of a fill's record: a fill submits its first buffer, which holds the header, last | the write; its completion | old; new |
| `header-write`, `header-landed` | the first payload write that starts below the payload write before it: a fill's header segment, its last data write and its lowest start | the write; its completion | old; new |
| `suffix-write`, `suffix-landed` | the first write into the delta region behind a payload write: the first suffix block behind a fill | the write; its completion | old; new |

The regions are those of the layout the owner sizes for the exercise's shape and pattern: the delta region
stands behind the checkpoint slots and the payload behind the layout's units. That layout is the tenure's
where the cycle began at a wipe, which removes the store, so the cycle's first tenure seeds the layout it
sized. A store that an earlier cycle left with a longer prefix puts the payload further out, and a write
into its delta region would count as a payload write; over such a store the arming is void. The owner tells
the wrapper the layout of the volume record its sizing read, ahead of the tenure's first driver, and where
that is not the sized layout the hold takes no write: the first write it would take passes on behind an
`unheld` line that says so, and the tenure runs on as one that holds nothing. A stored layout whose units
give no byte offset a device range can state is such a layout, and arms no hold where a record is armed
by it. The arming is void as well
behind a write's submit that unwound in the driver ahead of the hold's write: the driver may hold that
write, which the hold's count of the writes ahead of its own then lacks, so the first write the hold would
take passes on behind an `unheld` line that says so. The two segment states hold
the tenure's first payload write, so they need every class of the workload to give a record longer than the
shape's buffer, 16,384 bytes by default: a first fill of one write command would have its header's write
held as a later segment. The two header states need a fill of more than one write command. No command of
this tree refuses a workload that falls short of either: the refusal at `start` comes with the held start.

At this tree no command waits for `cell-trip` or prints a line for a hold. A cycle armed under an instant
holds its write, and its owner's unit then stays at the hold with nothing printed: a state that stands in
the first `start` and a state of the fill both end at the cell's limit, or at the interruption. The held
start and the case that runs the fill beside the trip record come with the change on top of this one.

With the named write in hand the wrapper reads the write's range through the driver into the write's own
buffer, digests what stood there, one SHA-256 for each piece of 4096 bytes, and puts the write's bytes back:
zero is never assumed, and a unit of the payload has a known old content. For a `-landed` state it also
digests, from that same read, the first bytes of each piece at each whole number of 512-byte sectors below
the piece's length. A `-write` state then keeps the
write from the device. A `-landed` state passes it on behind its `write` line, picks its completion and
withholds it from the cache where it states a whole transfer. Once the hold stands the wrapper appends the
`held` line, publishes `cell-trip` as a record whose publish is confirmed, and parks: the owner's
unit stays at the hold until the interruption or a `stop` ends it. The publish is three steps in their
order. The wrapper makes the entry `cell-trip-pending` durable, its file and its directory's entry: one
line that states the tenure as the trip record does, installed only where no entry stands at its name. It
replaces `cell-trip` in one synced act, the cell's publish of a record. And it takes `cell-trip-pending`
away, by a removal the directory's sync confirms, once that act returned. The trip record is renamed into
place only behind the durable mark: where the mark is not proven durable, or an entry of another writer
stands at its name, which stays, no trip record is installed, and the owner ends 1 with no park. A
`cell-trip` is a hold's record only beside no `cell-trip-pending`: `start`, the owner's admission, the
reading and the check each look for the mark behind their look at the trip record, and refuse a trip
record beside an entry at the mark's name, of any kind, or beside a name that does not read. They refuse
one as well beside the mark moved aside, an entry `cell-trip-pending.<pid>.aside` of the state directory,
or in a state directory that does not list or that holds more entries than the cell's scans admit (16,384,
the directory's two lock files not counted): the look for such an entry is counted as the cell counts a
scan, ends at the first entry past that bound, and a listing that was cut shows no mark's absence. The
mark's removal holds the mark at that name between the
step that takes it from its name and its unlink, and returns an entry to the mark's name where it finds
that the entry it took is not the mark. So each reader looks at the mark's name, then for such an entry,
then at the mark's name again, and takes no trip record while a removal of its mark can still return the
mark. `start` and
the owner exit 2, the reading states no unit and its reason, and the check reads `check:reading`, also
beside a report that an earlier reading made of that trip record. One fact comes ahead of that code: where
a completed write's piece fails its comparison, the check reads `check:completed-write`. The held unit is
credited in neither case. No step takes a mark away but the
publish that made it, behind its own return, and a wipe; nothing promotes a trip record that stands
beside one. An owner that ends inside the mark's removal, behind a publish that returned and behind the
unlink of the mark, leaves a trip record that a reader takes with no call of the
park behind it; the device stands as the hold left it. An owner that ends there ahead of that unlink, or
a removal whose unlink fails, leaves the mark aside as `cell-trip-pending.<pid>.aside`: every reader
refuses the trip record until that entry is taken away, by a wipe or, where the trip record is to be
read, by an operator who removes that one entry once no owner of the state directory runs.
The record is latched from the `held`
line on, so no later command reaches the device and no write's completion reaches the cache. The hold owns
its write's range: while a landed write's completion is outstanding, a later write over that range is
refused as behind a full queue, ahead of the device and with no line, and the cache submits it again. Where
the read at the hold is refused, fails or completes on a driver that is lost by then, where an earlier write
over the held range is still with the
driver at the hold, where the hold's trip record would pass the bytes its readers take, which a kept write of
more than about thirty mebibytes gives and a landed write of more than about 4.7 mebibytes, whose record
states seven more digests for each piece of 4096 bytes, where the driver refuses a landed write, where a landed write's completion
states no whole transfer or comes from a driver that is lost by then, and where the driver stops ahead of that
completion or its token is submitted
again behind a submit that unwound, the arming ends behind its `unheld` line with no trip record. Behind
each but the token's reuse the tenure runs on as one that holds nothing; at the first five the write or its
completion passes on. A lost driver refuses the write that passes on, and the tenure ends by that loss. A
command submitted under the token of a write whose submit unwound, the held write's
or another's, and whose completion the wrapper has not handed on latches the record, as a line that does
not sync does: the driver may hold that write, and
the record keeps its line with no terminal and takes no end of it on the token's reuse. The wrapper refuses
that command ahead of the device, and the tenure does not count as served. Where the driver took such a
write and gives its completion ahead of any reuse, the wrapper states the completion and hands it on, and
a later submit under the token is an ordinary one; the completion of the hold's own landed write is not
handed on but withheld there, as at any landing, and the hold stands. A write
that passes on behind a read at the hold that failed is submitted as it came and takes its own status from
the device, which the wrapper hands on unchanged. A status of the read at the hold, a deposing one among
them, does not latch the record: what the device answers the write reaches the owner by that write's
completion, as it would with no wrapper. The hold
takes a write only in the shape of its state's, as far as the state's name tells it with no layout: the
activation record is one unit at unit 8; a root slot's write is one block of at most 16,384 bytes at byte 0
or at the byte of its own length; and a write of a fill's state, a segment's, a header's and a suffix
block's, starts at or past unit 9, behind the root area and the activation record's unit, a suffix block
being one unit inside the delta region. A write of another shape passes on and is none of the writes the
root states count: a write that starts in the root area and crosses its end is no slot's write, and leaves
the first slot's still to come. A write
counts among the writes ahead of the hold's once the driver took its submit: a write the driver refused
counts for nothing, and a first slot's write that the cache submits again at its start, behind a refusal or
a failed completion, is not the second slot's. While the driver runs, the read at the hold waits on it under no
bound of its own: with no completion the owner stays there, with no line of a hold, until the cell's limit ends
its unit. The first look that finds the driver lost ahead of the read's completion ends the wait, as where the
kernel asks for the device: the owner says so in a line, the held write's submit unwinds, the device takes no
write, no trip record is published and the owner ends 1. Under `activation-write` the fencer's table keeps the
command, so the driver ends contained with an unproven stop. Under the other states the tenure's end stops the
driver. A trip record that does not
publish leaves the latched record and no park: the owner ends 1. The cell's publish renames ahead of its
directory sync, so behind a failure the record may stand at its name, whole, with no park behind it: the
wrapper cuts the entry there to no byte, in place, removes the name and tells what each step gave. An entry
that is cut and not removed is no trip record: `start` and the owner refuse it as an input, exit 2, and the
reading refuses the record. Where the failure shows that the entry at the name is not the file this publish
wrote, that entry stays as it stands. The cut and the removal are both best effort. Where the removal did
not return, the entry is not proven gone, and where the cut failed as well the whole record may stand at
its name, with no park behind it. The mark `cell-trip-pending` stands beside it, since only a publish that
returned takes the mark away, so the next `start` of the cycle, the owner, the reading and the check
refuse the record; the same holds where the owner's process ends between the trip record's rename and the
publish's return. Wherever
the entry is not proven gone, an entry that is not this publish's and stays among them, the
owner says, in a line that names `cell-trip`, that the record must be removed from the state directory
ahead of the next start, and it ends 1 as behind every trip record that did not publish. It writes that
line at once, past the queue in which the cell's owner keeps its lines until its tenure returns, so an
owner that is ended inside its tenure has still printed it; the line is a notice that may not reach a
reader, and the mark is what holds the record out. Where the mark's own removal does not return behind a
publish that returned, the owner looks at the mark's name. That removal moves the mark from its name
ahead of the steps that can fail, and a trip record beside no mark and beside no mark moved aside is one
a reader takes: with no entry
seen at the name the owner parks, so that a record a reader takes has a park behind it, and says so in a
line it writes at once. Beside an entry at the name, which holds the trip record out of every reader, the
owner does not park, ends 1, and says in such a line that `cell-trip` and `cell-trip-pending` must both
be removed. No reader took the record while the removal held the mark aside, ahead of the entry's return
to the name, since a reader refuses a trip record beside the mark moved aside. Ahead of that line it withdraws the trip record its publish installed: it cuts that file to
no byte while the record's name still holds it at one link, and removes the name where the name still
holds it. An entry of another writer at the record's name stays as it is.

`cell-trip` is one line, a JSON object: `record` (`cell-trip`), `form` (2), `run`, `cycle`, `ordinal` and
`started` as the header of `cell-writes` states them, `authority` (`gated`), `coverage` (`store`), `instant`,
`kept`, `start` and `len` of the held write, `old` and `new`, one SHA-256 for each piece of what the
range held at the hold and of the write's own bytes, and `prefixes`. For a landed hold `prefixes` holds, for
each piece of the range in the device's order, one entry for each positive multiple of 512 bytes below the
piece's length, in rising length: `offset` (the piece's first byte, counted from the range's start), `len`
and `sha256` (the SHA-256 of the first `len` bytes of the piece, as the read at the hold gave them). A piece
of 4096 bytes has seven entries, and a last piece of 512 bytes has none. For a kept hold `prefixes` is
empty: the medium still holds what the range held. A park is called only behind this record, so a command
that prints a line for the hold prints it behind the record.
Under a point of an invalidation the line also holds `removed`, the removals of the held block, as "The
point of a crash exercise's kill" states them; under every other instant it holds no such member.

A cycle arms once. A tenure arms only as the cycle's first, beside no `cell-writes`, and ahead of its first
driver's attach: the hold counts the writes a driver took from its arming on, so a record whose driver is
wrapped arms no hold. A later tenure finds the
record and records and holds nothing; under `control`, and with no instant, nothing is recorded or held. A
`cell-trip` that stands beside no `cell-writes`, one that does not read as a trip record, one that stands
beside `cell-trip-pending`, and one of another
tenure than the header of `cell-writes` states, by its run, cycle, start, start record and instant, are
refused inputs: `start` and the owner exit 2. These refusals stand under a named instant alone: a command
that names no instant, or runs under `control`, reads neither record. A trip record's line is taken only
where its range is one a device command names, in the shape of its state's write as the wrapper holds it
(one unit at unit 8 for the activation record; one block of at most 16,384 bytes at byte 0 or at the byte
of its own length for a root slot; a start at or past unit 9 for the six states of a fill, and one unit for
a suffix block), with one digest for each
piece of the range in `old` and in `new`, with the `kept` of its instant, and with `prefixes` as its hold
gives them: for a landed hold exactly the entries stated above for its `len`, in their order, each with a
SHA-256 of 64 lowercase hexadecimal digits, and for a kept hold none. A line that lacks an entry, states
one twice or out of order, or states one at another offset or length is no trip record, and neither is a
line of form 1.

Two states stand in the cycle's first `start`, whose owner issues their write ahead of its open:
`activation-write` and `root-slot-write` (with `root-slot-landed`, which this kind refuses). Over the
simulated disk the cycle's second `start` opens cold behind each of the two, and the cell's rules pass that
open. Behind `activation-write` the state directory holds no retained refusal. The cache's fresh sequence
writes that entry, `authority-refused-*`, when it refuses with a request to replace the volume (the rule
RetainedRefusal at the head of `crates/kestrike/src/failover/fresh.rs`). A tenure that is interrupted at its
activation write has refused nothing, so the next start takes the cache's restart sequence and opens cold.
The definition of the exercise `power-interruption` at its version 2 states a cycle of `activation-write` as
one whose second `start` is refused with `local` and `Retained`. That refusal does not occur at this tree:
such a cycle runs through its `check` as every other cycle does, with the held unit's reading judged as in
every other cycle.

### What the device must hold ahead of a cycle

The step `wipe`, as this guide states it, clears the state directory; what the cell does to the device at
that step stands outside this repository. The first start of every cycle behind it runs under one
session: the owner seeds the shard record at generation 1 (`records` in `gated/owner.rs`), and the fresh
sequence's own bump activates the first epoch. A second start that takes the cache's restart sequence
activates a later epoch under its own bump. So a cycle meets on the device what an earlier cycle of the
same session left there, where the cell's act did not clear it. Four things follow from the code. The
first two say what the cell's act on the device must cover ahead of the cycle's first `start`:

- **Unit 8 holds known other bytes ahead of a cycle of `activation-write`.** Unit 8 is the 4,096 bytes from
  byte 32,768 to byte 36,863 of the device: the activation record's unit is the first past the root area of
  eight units (`ROOT_UNITS` and `ACTIVATION_UNIT` in `crates/kestrike/src/failover/records.rs`), a unit is
  4,096 bytes, and the record is one unit (`RECORD_LEN` in `crates/kestrike/src/storage/volume/activation.rs`).
  The record states the magic, the version, the volume's name, the generation, the epoch, the session and a
  crc32c (`Activation::encode`), and nothing of a cycle: under one session every cycle writes the same bytes.
  Over a unit 8 that an earlier cycle activated, the hold's two images are one. Where the reading reads
  the unit whole as that one image, its unit states `same` true, and the held unit's fact is
  `check:held-unit`, since such a unit shows neither a kept write nor a landed
  one. Where that cycle's second start opens, the cell's own check passes and no fact of the reading
  ahead of the held unit's fails (`Report::verdict` in `reading.rs`), the check behind it prints
  `check:held-unit` as the reason of its `RESULT`, and its `READING` line states the unit. The member `same` is the equality of the trip record's two images, piece for piece, and tells
  nothing of the bytes the reading read: a reader reads the unit's `whole` first, and a unit whose `whole`
  is `torn` is torn whatever `same` states. Where `whole` is the image the hold requires, `same` tells such
  a cycle from one that showed a kept write. The activation admits the unit
  whatever it holds: ahead of the record's write the fresh sequence reads the root slots and the signature
  places of its look and never unit 8, and the
  step writes the unit, reads it back and holds the read-back to the bytes it wrote (`Fresh::activate` in
  `crates/kestrike/src/failover/fresh.rs`; `ActivationStep` in `activation.rs`). Zeros are such other bytes, and the activation admits a unit 8 of
  zeros; the next rule states what the root area holds beside it.
- **The root area holds no root of an earlier cycle ahead of a cycle of any state.** The fresh sequence's
  look, ahead of the activation write, probes both root slots and ends the start where a valid root stands
  at or above the tenure's session, with `StaleSession` as the start's code and nothing written (`first`
  in `crates/kestrike/src/storage/recovery/look.rs`, by `decide` in
  `crates/kestrike/src/storage/recovery/root.rs`). Under one
  session an earlier cycle's roots are such roots, so over a head that an earlier cycle formatted the first
  start of a cycle of any state is refused ahead of its activation write, whether or not unit 8 was given
  other bytes, and a cycle of `activation-write` reaches no hold there. Over a
  root area of zeros, bytes 0 to 32,767, the start formats anew and opens cold. A cycle of
  `activation-write` over such a root area ends its first start at its hold. Its second start takes the
  cache's restart sequence, whose own bump activates the second epoch, and then opens, so it issues the
  probe under that later session. Over a root pair that `decide` admits, the probe refuses
  `StaleSession` where a valid root stands at or above that session, as a root that the second start of
  an earlier cycle wrote does. Where every valid root stands below it, as where the first start of an
  earlier cycle alone wrote the head, the start resets the root pair under its own session and keeps the
  format ID of the highest root it found (`Decision::Reset`). Over a root area of zeros it formats anew
  and opens cold. An earlier cycle can have left either kind of root, and zeros cover both, so the rule
  stays one for a cycle of every state: the root area holds zeros ahead of the cycle, beside unit 8.
- **A root slot's write is not the bytes an earlier cycle left, and a suffix block's second image comes
  from what the block records.** A root block carries the format ID, sixteen bytes that a formatting draws
  once from the system's
  entropy (`FormatId` in `crates/kestrike/src/storage/recovery/block.rs`; `format_from` in
  `crates/kestrike/src/storage/volume/metadata.rs`). Over a root area of zeros the start formats anew, so
  the first root slot's write is held with two images. A suffix block carries no format ID: it is a delta
  block, a record header under the shard's delta key with the block's sequence number and the session, and
  the mutation records behind it (`crates/kestrike/src/storage/recovery/delta.rs`). So a formatting alone
  gives the first suffix block of a fill no second image. Neither does another seed by itself: the block
  stores no seed and encodes no byte of the payload. In a workload of more than one class, though, the
  seed draws each key's class, and a class whose metadata and body sum to another length changes the
  tail or the extents that the insert states, so another seed can give the block a second image there
  and need not. The insert states neither the metadata's length nor the body's, so a class of the same
  sum and another split changes nothing in the block. The insert that a fill's block records states the object's key, its allocation,
  the session, the version, the record's tail and extents and the expiry pair, whose deadline counts
  nanoseconds since the epoch from a reading of the clock
  (`crates/kestrike/src/storage/portable/pair.rs`). Over the block an earlier cycle landed at the same
  place, the first suffix block of a fill is held with two images where one of those fields differs, as
  the deadline of a pair can between two cycles and need not: another reading of the clock does not
  by itself give another pair. Where every field is the earlier
  cycle's, the two images are one.
- **A segment's and a header's write follow the fill's seed.** The held units of a fill lie past the root
  area and unit 8: the delta region begins behind the checkpoint slots, at unit 9 or later, and the payload
  behind the layout's units. A zeroing of bytes 0 to 36,863 reaches none of them, so their old image is what
  an earlier cycle left there. A record's payload is the pattern's bytes, a function of the seed, the key,
  the version and the length alone (`content` in `cell/ops.rs`, which the gated fill calls in
  `gated/ops.rs`): a SplitMix64 stream, of which every eight-byte word is another under another seed. A
  later segment of a record holds payload bytes. The header segment opens with the record's fixed fields,
  108 bytes: the key, the allocation, the session, the version and the lengths, which do not follow the
  seed for a key of one class, and two checksums; then one crc32c for each chunk of the payload, and then the payload, which do
  (`crates/kestrike/src/storage/record/header.rs`). In a workload of more than one class the seed draws
  each key's class, and the lengths follow the class. So a fill of the same keys, versions and classes under another seed than an earlier cycle's
  writes another word at each eight-byte word of the payload, and not other bytes into every held piece:
  a piece that holds a whole word of the payload has other bytes, and one that holds less of it need
  not. The last piece of a record's last segment holds the record's last bytes and zeros behind them
  (`submit_segment` in `crates/kestrike/src/storage/writable.rs`), and can hold one payload byte, which
  two seeds can give alike. A fill under the same seed,
  key and version writes the same payload, and where its record lands on an earlier cycle's the unit's two
  images are one.

Three cases over the simulated disk hold these, each a cycle in a state directory of no earlier entry over
the device as an earlier cycle left it. Every row of this table is a row of one of them:

| The later cycle | Zeros laid ahead of it | Its first start |
| --- | --- | --- |
| `activation-write` | units 0 to 7 | held; the trip record's two images are one; the reading states `same` true and fails as `check:held-unit` |
| `activation-write` | units 0 to 8 | held; two images; the unit reads `old`, and the reading states no failing fact |
| `root-slot-write` | none, or unit 8 alone | refused as `StaleSession`; no write of the state's and no trip record |
| `root-slot-write` | units 0 to 7 | held at byte 0; two images |
| `segment-write` | units 0 to 7 | opens cold; held; two images |
| `suffix-write` | units 0 to 7 | opens cold; held over the suffix block the earlier cycle landed at the same place; two images |

The first two rows are the cases of a cycle of `activation-write` over the record an earlier cycle left and
over a unit of zeros; the others are the rows of the case of a start past its activation.

## The reading

The cycle's second `start`, the one that finds the cycle's `cell-writes` under the same two words, reads the
device before its owner writes to it. It replays `cell-writes` by the reader's rules above over pieces of 4096
bytes. A write with a `completed` line whose `ok` is true settles the pieces it covers, with its digests. A
write the device refused changes no piece. A write with no recorded terminal, neither a `completed` nor a
`refused` line, leaves a settled piece under it settled, since the device may not have taken the write, and
adds its own digest to what the piece may read as, since the device may have. A qualified write
with a `completed` line whose `ok` is false is judged the same way, against both images: its failure states
no whole transfer, and the piece under it holds the bytes that stood or that write's. These two are the
unresolved writes. Any other write with a `completed` line whose `ok` is false opens the pieces it covers
at their full extent, since the record says nothing of which of those bytes the device holds; an open piece
is compared with nothing. The reading then reads each piece from the device
and holds its SHA-256 to the digests the record admits for it. A short read counts as a piece the device does
not hold; a read is short where it gives fewer bytes than the longest image the record admits for the piece,
so the shorter last piece of a completed write under a later write's whole piece is read at the whole piece.
Every piece is due at the most bytes a write of the record named there, whatever that write's fate but a
refusal: a read that holds the piece's images and gives fewer bytes than that is no read of the piece, and
leaves the reading unmade as a piece with no image that reads short does. So a completed write of a part of
a piece that an unqualified write failed over is held to its own bytes, and the device still owes the
rest of the piece. The reads take the pieces the reading compares first, in the device's order, and the
pieces it holds no image of behind them, so a piece with other bytes than the record admits is found
ahead of any piece with no image that the road cannot give.

Every piece that the record names under a write the device took or may have taken is read, also where the
record holds no image of it: only a write the device refused names no piece. The record holds no image of an
open piece, of a piece under unresolved writes that no completed write stands under, outside a judged
unit, and of a piece under two or more unresolved writes of which one is not qualified and one states another
image than the piece stood as. The first write of a fill to
fresh space, in flight at the cut, is the ordinary such write. The reading asks the device for each of these
pieces, at the most bytes a write named there, and judges it by nothing: read whole, its bytes fail no
verdict whatever they are, since a first touch read whole is no proof of a write unit and no trial of one.
A piece of these that the road gives no read of, or a short one, leaves the reading unmade: the report
states the piece unread with the reason, the reads end there, and `check` reads `check:reading`. The report
counts apart the pieces due for a read (`due`), those of them it compares with an image (`settled`), the
compared ones the road read (`read`) and the others it read (`touched`), so a reader of one cycle can tell
a first touch that was read from a piece that was compared, and sees a cycle that held no first touch at all
where `due` equals `settled`. One kind of first touch is not among `touched`: a piece of a write compared
whole that no completed write stands under. It is compared with that write's image alone and passes with
any bytes beside pieces that read as they stood, since the record holds no image of what stood there. Such a
write is a trial of its unit only at the pieces a completed write stands under, so `whole` less `same`
stays the most trials a cycle can hold and overcounts them by each such write.

Whether a write is one unit is the cache's own rule and no length of a buffer. The cache derives a
persistence profile from the facts of each driver attach, and that profile qualifies a write by its start
and length: a length of whole sectors that the profile's unit admits, a start at a multiple of the length,
no crossing of a boundary or a stripe the profile keeps, an end inside the namespace. The reading in the
`start` command holds no attach, so the record carries the attach's facts whole and the rule's answer: the
wrapper asks the profile of the attach that passes a write on and states the answer in the write's line as
`qualified`, beside the attach's number. The reading takes neither on the record's word. It derives each
attach's profile again from the facts its line states, through the cache's constructors and
`PersistenceProfile::derive`, asks that profile for each write with `PersistenceProfile::qualifies`, and
refuses a record in which a write's `qualified` is another answer, in either direction, or in which nothing
derives it. It holds no second copy of the rule. On the cell's volume the exercise expects, from its own
reading of the device's profile, that the lines state as qualified the commands of 4,096, 8,192 or 16,384
bytes whose first byte lies at a multiple of their own length and that cross no kept boundary. What the
derivation does not hold is the facts themselves: they are the driver's statement at its attach, as the
wrapper recorded it, and the reading holds them to no second reading of the device.

A piece under a write of the record that the reading does not judge is counted as unjudged, and the report
states the count: an open piece, a piece under unresolved writes that no completed write stands under,
outside a judged unit, and a settled piece that read whole as neither image under a write the profile does
not qualify (below). An unjudged piece is read, and its bytes change no verdict; the count says how much of
what the tenure wrote the reading left without a judgment.

A settled piece under no later write must read as its completed write's bytes. A write that completes over a
piece replaces what the writes ahead of it left there, an unresolved one among them: the reading takes
the record's order as the device's for two writes over one piece. That order is the one in which the wrapper
stated the writes. Where two writes of one piece were outstanding together and both completed, the device
may have taken them in the other order. The reading still holds the piece to the write the record states
last: where the device took that write first and then lost the other, the piece reads as the record's last
write and passes. The exercise issues one write at a time, so its record states no two writes outstanding
together; the replay does not refuse a record that does. Where the replaced piece is one of an
unresolved qualified write's, the reading has lost what told whether that write landed, which it tells by
all of the write's pieces together: a record in which another piece of that write is still unresolved at
its end does not replay, and neither does one in which an unqualified write failed over such a piece and
opened it. The write's shorter last piece lies under it as its other pieces do, so a later write over that
piece is such a write too. Writes that complete over each remaining piece of the qualified write settle them
again.

The plan of the reading is built on one principle. The reading passes a medium only where some history
that the record admits gives it: every completed write landed; every unresolved qualified write landed
whole or not at all; an unresolved write that the profile does not qualify may have left each of its pieces
in any state. And a qualified write is judged by all of its pieces together or not at all: where the
comparison cannot see what the write left at one of its pieces, a remaining piece that reads as the write's
no longer shows that the write landed, a completed write lost under it would pass as the write's image, and
the record does not replay.

An unresolved write
that covers a settled piece is compared whole, as one unit, only where the profile derived for its attach
qualifies it: all of its
pieces read as that write's, or all read as they stood under it. A third image fails, and so does a mix of
pieces that each read as one of the two writes'. The unit's pieces that no completed write stands under are
read with it. They must read as that write's beside settled pieces that do, and pass with any bytes beside
settled pieces that read as they stood, where the read gave the piece whole: the record states no earlier
content for them, so the reading cannot
tell that write's bytes there from bytes an earlier cycle left. Unresolved qualified writes that are
identical, by their start, their length and their digests, are one unit together, a failed write and its
retry: the unit landed where one of them did. Every other write with no recorded terminal,
whatever its length, is judged at each settled piece alone: the piece reads as its completed write's bytes
or as that write's. Under a write with no recorded terminal that the profile does not qualify, a
piece that read whole as neither of those images is no failure. The cache's landing rule (the head of
`crates/kestrike/src/storage/device/profile.rs`) gives all old or all new bytes only for a write whose range
qualifies, and lets any other write leave arbitrary bytes in its range until a successful completion, so
such bytes are no evidence of a lost completed write: the reading counts the piece as unjudged, and the
report's `neither` states how many it found. A piece that read short fails under any write.
A range so judged is the application's verdict on its bytes and no trial of a
write unit. The report lists the unresolved writes it compared by the rule that judged each, the whole ones
apart from those judged by piece. An unresolved write that covers no settled piece settles nothing: its pieces
are read, judged by nothing and counted as unjudged. A piece that no completed write stands under has no
image of what it stood as, so outside a unit it stays read with no image, as the first touch of a fill does.

The record states the order in which the wrapper stated its writes, and no order in which the device took two
writes that were both unresolved. A piece under unresolved writes that are not one unit is therefore held to
what every order of their landing can leave there, where the record can say it:

- Where a completed write stands under the piece and each of the unresolved writes over it states that
  write's image, by its length and its digest, no order of landing changes what the piece holds. The
  reading holds the piece to that one image, and each of those writes keeps its unit judgment over its
  other pieces. That holds where each of those writes is qualified: where one of them is not, the landing
  rule lets it leave other bytes at the piece, which pass as neither image and are counted in `neither`.
- Where a completed write stands under the piece and each of the unresolved writes over it is qualified, the
  piece holds the image it stood as or one of theirs. It is compared against that set and never read with
  no image: other bytes there read `check:completed-write`. This is the whole judgment only for writes of
  that one piece.
- Where one of the writes is not qualified, or no completed write stands under the piece, the record holds
  no image of the piece. The reading reads it, behind the compared pieces, and judges it by nothing, and
  the report counts it apart, in `overlapped`, as the reading's told line does. The pieces of an
  unqualified write that lie under no other unresolved write are judged one by one.

Where a qualified write's unit cannot be judged whole, the record does not replay: the report's `unread`
names the rule and `check` reads `check:reading`, never a pass. That is an unresolved qualified write of
more than one piece, over a settled piece, that shares a piece with another unresolved write that is no
identical write, qualified or not, unless every write over that piece states the image it stood as: the
shared piece may hold the other write's bytes whether or not the unit landed. And it is, as stated above, a
qualified write from under which a later write of any fate took a piece. A finer rule, by the images that
each order of landing gives, could judge some of these records; the reading refuses them.

A record replays for a reading only where the device can hold no later tenure's writes: its header states an
earlier start than the reading's, at most 64 starts back, and no start between the two entered a tenure. A
tenure record of such a start that is not the run's and cycle's refuses the replay as well. So does a record
whose header states another start record, by its digest, than the one that stands at the header's ordinal: the
start that created the record is not the one whose records stand. And so does a record whose writer is not
the cycle's first tenure: a start ahead of the writer entered a tenure, by the cell's tenure records, or left
a tenure record that does not read or is not the run's and cycle's. The device may then hold completed writes
of that earlier tenure, which the record does not state, so a reading of the record alone would pass them
unread. A record in which
the shorter last piece of a write that the device took, may have taken or failed lies over a
longer settled piece at the record's end
does not replay either, since no digest holds that piece's remaining bytes, which a completed write left
there: opened, the piece would pass them unread. A later write that completes
whole over the piece settles it again, and one that fails over the whole piece opens it where the profile
does not qualify it. A whole line of more than 1 MiB, the header's among them, refuses the record ahead of its
decode: the wrapper writes no line near that length. A write's line, a read's line, a hold's line or an
`unheld` line that states a byte past
`KESTRIKE_CELL_BYTES` refuses the record for a reading on either road: the wrapper stood under the cap of
those bytes, which refuses a command past them ahead of its line. The cell's reader of that variable refuses a
count that is no multiple of 4096 at every start, so the cap is a whole count of pieces.

The reading takes one of two roads to the device, and its report states which:

| Road | Where it runs | What it reads through |
| --- | --- | --- |
| `kernel` | in the `start` command, at its bind step, ahead of the driver bind | the kernel's block node of `KESTRIKE_CELL_DEVICE`, opened as the cell's own read of the node opens it: for reading, with direct I/O, following no link, and admitted only as a block device whose numbers are the namespace's and whose serial is the volume's, the serial read as the cell reads a device's identity, less its line feed and its trailing blanks alone. It reads one aligned unit of 4096 bytes a read, none that ends past `KESTRIKE_CELL_BYTES`, the bytes the exercise's commands may touch on the device (the owner's driver stands under the same cap): a record with a write's or a read's line that states a byte past them is none the wrapper stated and does not replay, so the report states the line and no piece read. The start waits a quarter of `KESTRIKE_CELL_LIMIT_S` for its reading: seven eighths of that quarter for the node's reads, and the last eighth for the reading to let the node go behind the stop. |
| `attach` | in the start's owner, at the hand-over of its tenure's first driver to the cache | the driver the owner attached: one unit a read into a maintenance buffer of the tenure's arena, each read's completion picked ahead of the next read. The record's lines are held to the capacity that driver states, the cap of `KESTRIKE_CELL_BYTES` it stands under, as on the first road. |

The start takes the first road. A reservation the first tenure left standing can refuse the kernel's read:
every reservation of the cache is of the exclusive type, under which a registrant that does not hold has no
access. Where the node does not open, is another device's, refuses a read or gives no answer in time, the
start's report states the reason as `unread`. The start then goes on to its bind, and the reading's outcome
ends no `start`, with two exceptions that the paragraphs below state: a reading that still holds its
admission to the node at the end of the start's wait, and a report that did not publish and could be neither
cut nor removed. The
report keeps what the node's reads had observed by then, a piece that read short or with other bytes among
it: the end of the start's wait erases no observation, and beside a failed piece the owner takes no second
road. Reads that had observed every piece when the wait ended are a whole reading. The wait has two parts.
The end of its first part, seven eighths of the quarter, ends
the reads: the reading looks for it ahead of its open of the node, behind that open and behind each read,
and begins nothing once it has seen it. The open or the one read that was under way then runs
to its return, and nothing takes it back from the kernel; the reading lets the node go behind that return and
answers. The start waits the second part, the last eighth, for that answer, so a reading that is slow but
moving has let the node go ahead of the bind, and its report holds what it observed up to the stop. Where no
answer comes inside that eighth, the report says that the reading may hold the node, and the node stays open
until that read returns.

The reading opens and reads the node under an admission that it shares with the start, under one lock. It
takes the admission ahead of its open and gives it back once it has let the node go, and the end of the wait
for the reads closes the gate. A reading that comes to the gate behind that close opens nothing. One that
was admitted and has not given its admission back by the end of the last eighth still holds it, wherever it
stands: ahead of its open, inside it, inside a read or between two. The bind step then refuses by itself,
with the reading's reason and ahead of the binder's own check, so no bind starts beside a reading that may
yet open or read the node. A reading that gave the admission back and has not answered yet has let the node
go: the start takes what the reading noted in the answer's place, and the missing answer alone refuses no
bind. The start reads the admission once, at the end of that eighth: ahead of its look
at what the reads had observed and ahead of the report's publish. A reading that gives the admission back
behind that, as one whose last read returned while the report was published, still refuses the bind, since
the report may not hold what that read observed. A node that holds one read past a quarter of the limit, and a reading that was
let through and then stood still, are the cases in which a `start` ends
behind its reading, by its bind's refusal, with the report stating the pieces unread.

That gate is one start's own, and a `start` whose bind step refused gives the directory's lifecycle lock
up while its reading may still open, read or hold the node. Across the starts of a state directory the
exclusion is a lock of the directory's: the file `cell-node.lock`. A gated `start` opens it at its bind
step in the state directory it holds, creating it where none stands and following no link, and takes the
kernel's exclusive lock on it (`flock`) without waiting, ahead of its reading's open of the node and of the
binder's bind, also where it makes no reading. The start holds the lock through its bind. Its reading holds
a reference of its own, which it gives up once it has let the node go, so a reading that outlives its
start's wait keeps the lock behind the bind step that refused beside it, for as long as it may open, read
or hold the node. A later `start` of the directory that finds the lock held refuses at its bind step, with
`cell-node.lock` named in its reason, and ends as a `start` does for a refused bind: it waits for nothing,
its reading opens no node and writes no report, and its bind does not enter the binder. So does a `start`
that cannot establish the exclusion: the file does not open, is no regular file, or is not the file its
name holds behind the lock's take. The kernel drops the lock with its last holder's reference, which is
behind the node's release and the bind's return, and at the death of the process that holds it; no entry
that expires stands for a release. The lock belongs to the file's open description and every take opens
the file anew, so a second take in the holder's own process, by any thread, conflicts as another
process's does. A child that the holder's process forks while the file stands open holds a descriptor of
that description until its exec or its end, and the kernel keeps the lock until then: a `start` that
comes inside that window finds the lock held, refuses as above, and can be made again. The binder's own
checks stand behind the admission as before, its in-use check and its count ahead of the driver's move
among them. The file is one more entry of the state directory, inside the reserve the start confirms, and
the gated module removes it at no time.

The owner of a start whose reading left something unread finds its own start's report with no piece failed,
and takes the second road ahead of the cache's first command. The report is that start's own only where it
states the digest of the start record that stands for the start; a report that another start of the same
ordinal left is none of this owner's, which is then refused as beside no report. The owner takes the second road only where the report states a writes record,
the one its reading replayed, and only
while that record stands, by the start its header states and the digest of its bytes, and the second road
replays that record alone: no command of the cell writes the record between a start's bind step and its
owner's adapter, so a record that changed between the two roads leaves the first road's report standing with
what it left unread, or a report of the second road that states the record as not the first road's. The
entry at the trip record's name is held the same way. Each road looks at that name once, ahead of its
reads, and its report states what stood there (`trip`); the owner takes the second road only while the entry
the first road found still stands, by the digest of its bytes, or none stands where none stood, and the
second road reads the unit of that entry alone: an entry put at the name between the two roads leaves the
first road's report standing, or a report of the second road that states the entry as not the one the
first road found. An entry that did not read on the first road owes no second road. A report
whose record did not replay states none and owes no second road: the first road's refusal stands, whatever
record stands by then, and `check` reads `check:reading`. On either
road the report states the digest of the start record that was read once, ahead of the reads: by the start
at its bind step, and by the owner when it finds the reading owed. Nothing reads the record again at the
publish, so a start record put at the ordinal behind that is not the one the report names, and `check` holds
the report to the record that stands.

A later tenure runs only behind a report of its own start. The owner of a start that finds the cycle's
`cell-writes` looks, at its admission, for a `cell-reading` that reads, that is of its run, its cycle and its
ordinal, and that states the digest of the start record that stands for its start. Where none stands the
owner exits 2 with the report it misses named in its line, ahead of its lock, its tenure record and every
custody step, the attach of its driver among them: it issues no device command, and the device stays as the
interruption left it. Its `start` then ends with 1, for a unit that ended with no open record, and `check`
reads no pass over that cycle: beside a passing verdict of the cell it reads `check:reading`. A report of the owner's own start passes this admission whatever it states, a failed
piece and a record that did not replay among it; `check` judges it. The owner looks again where it chooses
its tenure's adapter, behind the bind and the custody steps, and a tenure that finds no such report there
is refused with the code `reading`. Three starts leave no report of their own. A start that reuses a
standing bind runs no bind step and reads nothing. A start that read its words beside no `cell-writes`
built no reading, and one that then launched its owner behind another start's whole tenure, which began the
record, still runs its bind step with no reading. And a start whose report did not publish left none. The
owner of each is refused, so none of them writes over a device that no reading of its start read. The
refusal comes ahead of the owner's device commands and not ahead of its start's bind: the start that read
its words beside no record has bound by then. The cycle's first tenure, which begins the record, and a
tenure under `control` or with no instant, which reads no record, need no report.

At this tree the second road gives no read on a cell. The gated connect starts the device rig's driver under
the medium gate, where the driver refuses every read and write until its fence's gate pass, and the second
road reads at the hand-over of that driver, ahead of the fence. So the road issues no medium command ahead of
the fence on hardware: the driver refuses each of its reads, the report states the pieces unread, and `check`
reads `check:reading`, never a pass. Over the simulated disk the adapter's driver has no medium gate, and the
road reads. A road that reads behind the gate pass and ahead of the cache's first write is not built.

Further limits of the reading. Where the attached driver takes a read and never reports its completion, the
read holds the owner, and nothing in the owner ends it. The start that launched the owner waits
`KESTRIKE_CELL_LIMIT_S` for the owner's open record and then stops the owner's unit, and the service manager
ends an owner that has not exited inside the unit's stop timeout, half the limit. So the start's limit
bounds the start's wait, and it is the unit's stop that ends the read; an owner whose start is no longer
there to stop it stays until `stop` or `kill`. The reader holds a record of up to 256 MiB
as its decoded lines, inside the replay's budget of write lines, of their pieces and of attaches. The record, the report and the start
and tenure records are the cell's own files in a state directory of mode 0700 that the command's user owns:
the reading and the check hold them to each other, and claim nothing against an actor who writes that
directory as its owner.

On either road the reading precedes every write of the second start and passes through no serving owner. The
first runs ahead of the bind that gives the owner its driver, and the second ahead of the cache's hold of that
driver. The report is replaced by the cell's own publish of a record: the report is written and synced under a
staging name, renamed over `cell-reading`, and the directory is synced, each ahead of the cache's open. A
reading whose publish fails at any of those steps first cuts the entry at `cell-reading` to no byte, in
place, and then removes the name, so neither a new report whose entry
may be unsynced nor the report of an earlier reading stands, and `check` reads `check:reading`: a report
passes only where it was synced ahead of the cache's open. A removal counts as done only behind the sync of
the directory: where that sync or the directory's open fails behind the unlink, with whatever error, the
removal failed and the reading tells it as failed. The cut is the file's own and holds without the
directory: an entry that the failed removal leaves, or that comes back where the removal's sync did not
return, is an empty `cell-reading`, which is no report, and `check` reads `check:reading` over it. The
reading cuts only what the name holds alone: it looks at the entry it opened, and one that is no regular
file, or a file that another name holds too, as a report kept by a hard link outside the state directory,
stays uncut with its bytes and counts as a cut that failed. Where the
cut fails and the removal fails too, an entry may stand that no publish proved, this reading's report, whose
file was synced and whose directory's sync did not return, or an earlier reading's. The reading then tells the three failures and the start goes
no further: on the first road the bind step refuses with the reading's reason and `start` ends as it does
for a refused bind, with no owner launched; on the second the owner's process ends ahead of the cache's
open, behind the lines its command had queued by then, written to its error stream. An operator then finds in the state directory the start's record, the entry `cell-reading` that could
be neither cut nor removed, and no open record of that start; the start's output, or on the second road its owner's, names the three failures
and says to remove `cell-reading` ahead of the next start, whose reading replaces the entry by its own
publish where it stays. A report whose line would pass the 1 MiB that the readers of that line take is not
published where it holds no failed piece: the reading tells the two counts, cuts and removes `cell-reading`,
and `check` reads `check:reading`. One that holds a failed piece is published cut to that bound: `whole`,
`by_piece`, `same` and `profiles` are empty, `unread` states the cut, and the counts, the record's digest
and the failed piece stay, with the kept reads behind the line. `check` reads `check:completed-write` from such a report where the kept reads, compared with its own replay of
the record, show a failed piece, so a piece that read with other bytes is not told as a reading
that could not be made.

`cell-reading` holds the report's line and, behind it, the reads the reading kept. The line is the file's
first and keeps the 1 MiB bound of a record's text; the reads behind it are read by the gated module alone,
through the cell's bounded reader under a bound of the reading's own, 128 MiB. The second line counts the
kept reads and binds them to the start and to the writes record by the two digests the report's line
states: `{"kept": n, "started": ..., "writes": ...}`. Then one line a read follows, in the order the reading
read the pieces: `[start, given, {"len": "sha256", ...}]`, the piece's first byte, the count of bytes the
read gave, and the SHA-256 of those bytes at each length of an image the record admits for the piece that the
read reached, and at no other length. The count is at most 4096, the bytes of one read. A piece with no image has no digest. The report's reader takes no
file whose read states a count past 4096, or a digest at no byte or at a length past the count, and the
check reads `check:reading` for a kept read that lacks a digest at a length it reached or holds one at
another length. A read costs about 90 bytes: about 23 MiB for the pieces
of one gibibyte, and under 105 MiB for the 1,048,576 pieces a replay retains at most, so every file a reading
writes is inside the bound. A file that is not, byte for byte, a report's line with that line of its kept
reads and one line a read is no report; a report's line alone is none.

The verdict of a reading is one comparison, of the plan with what each read gave. The reading steps it
behind each read, and its line states the result: the counts and the failed piece. The check runs the same
comparison again, over the kept reads and its own replay of the writes record, and holds the report's line
to it: the line's word is taken for no piece. Where the kept reads show a piece that read short of its
longest image or as no image the record admits, `check` reads `check:completed-write`, whatever the line
states. Where the line's `read`, `touched`, `neither` or `failed` is not the comparison's, where the kept
reads are fewer than the pieces the record has the reading read, are not of the plan's pieces in their
order or go past its last, and where the report's file holds no line of kept reads, `check` reads
`check:reading`. One `failed` is not the comparison's and is no such mismatch: the line states the first
piece the comparison failed, and where it failed none, the completed write that the read at a landed hold
found lost. The check holds that loss by the trip record it finds and its own replay, ahead of the
comparison and of the line, and reads `check:completed-write` for it; a line that states such a piece
where the trip record shows no loss reads `check:reading`. The kept reads bind the report's verdict to
the writes record inside the one state directory: a line rewritten over them, or a reading that misstated
its own reads, no longer passes. They add no defence against an actor who writes that directory as its
owner, who can write the reads as well as the line; the limit stated above stands.

The report's line is a JSON object:

| Member | Value |
| --- | --- |
| `record`, `form`, `run`, `cycle`, `authority`, `coverage` | `cell-reading`, 2, the run and the cycle, `gated`, `store` |
| `ordinal` | the start that read |
| `started` | the SHA-256 of that start's own start record, which states its boot and its clock readings; null where the record did not read |
| `road` | `kernel` or `attach` |
| `writer` | the start whose tenure `cell-writes` states; null where the record did not replay |
| `writes` | the SHA-256 of the bytes of `cell-writes` as the reading read them, a torn last line among them; null where the record did not replay |
| `due` | the count of the pieces the record has the reading read: every piece it names under a write the device took or may have taken. It is `settled` with the pieces the record holds no image of, which are `unjudged` less `neither`, with `overlapped` |
| `settled` | of those, the count of the pieces the reading compares with an image: the settled pieces, and the pieces of a judged unit that no completed write stands under |
| `unjudged` | the count of the pieces that the reading does not judge: the pieces a failed write opened, the pieces under one unresolved write that no completed write stands under, outside a judged unit, and the pieces `neither` counts. The first two kinds are read and compared with nothing |
| `overlapped` | the count of the pieces under two or more unresolved writes that the record holds no image of: one of the writes is not qualified and one states another image than the piece stood as, or no completed write stands under the piece outside a judged unit. The reading reads them and compares them with nothing: they are no trial, and are counted apart from `settled` and from `unjudged`. A piece whose unresolved writes all state the image the completed write under it settled is held to that image, one whose unresolved writes are all qualified is held to the set of that image and theirs, and both are counted in `settled` |
| `whole` | the numbers of the unresolved writes that the reading compared as one unit, each qualified by the profile of its attach; identical writes, a failed write and its retry, are one unit and each is listed. Where the reading read every piece (`read` equals `settled`), `whole` less the writes `same` lists is the most trials of a write unit the cycle can hold, and no exact count of them: a write outside `same` is still no trial where the record cannot tell its two images apart, as where one of its pieces has no completed write under it and its other pieces state the bytes that stood, since the reading passes any bytes at such a piece beside pieces that read as they stood. The lists state the rule the replay gives each write, and `read`, `failed` and `unread` state what the road read |
| `same` | of the writes in `whole`, the numbers of those whose old and new image are equal at every piece the reading reads for the write: under each of those pieces a completed write's piece of the same length and digest stands, as where the capture of a checkpoint writes a unit again with the bytes it holds. The list is computed over those pieces alone, from the record: a write with a piece that no completed write stands under is not listed, whatever its other pieces state. Such a comparison checks integrity, that the unit's bytes stand, and is no trial of the atomic unit |
| `by_piece` | the numbers of the unresolved writes that the reading compared at a settled piece alone: a write the profile does not qualify, and a qualified write at a piece it shares with another unresolved write that is no identical write, where the piece is held to one image or to the set of the images. Such a range is the application's verdict on its bytes and no trial of a write unit |
| `profiles` | the summary of the profile of each attach of the recorded tenure, in the record's order, as the attach's line states it and as the replay derived it again from that line's facts: null, or the profile's summary |
| `trip` | what the reading found at the name of `cell-trip` in its one look ahead of its reads: null where no entry stood, the SHA-256 of the entry's bytes where one stood and read, whether or not they state a trip record, and false where an entry stood that did not read. It is stated whatever the reading then read; where `held` states a unit, the unit's `trip` is this digest |
| `held` | null where no `cell-trip` stood beside a record that states no hold: the cycle held no unit, which by itself puts no reason into `unread`. Null as well where the reading took no trip record (one it refuses, or none beside a `held` line), where the road gave no read of a piece of the unit, and where the record did not replay; `unread` then holds a reason, which is the reads' own where they ended first. So null alone does not show a cycle that held no unit. Else what the reading read of the unit the hold left: `trip` (the SHA-256 of the trip record's line as the reading read it), `instant`, `kept`, `start` and `len` as that record states them, `read` (what the read of each piece of the unit that the road read gave, in the device's order, in the form of a kept read: the piece's first byte, the count of bytes given and the SHA-256 of those bytes at each length of an image of the piece that the read reached; it holds fewer entries than the unit has pieces where the reads ended inside the unit), `pieces` (the class each of those pieces read as: `old`, as the piece stood at the hold; `new`, as the held write's; `torn`, as neither, a short read among them; a piece whose read gave both images, as the read of a piece that is one in both images can, has the label its hold requires, and one whose read gave neither is `torn` whatever its two images are), `whole` (`old` where every piece of the unit was read and gave what it held at the hold, `new` where every piece gave the held write's bytes, the image the hold requires where every piece gave both, else `torn`; a piece that is one in both images does not make a unit that read whole as the other image `torn`, and a unit read in part is `torn`, with a reason in `unread`, and the check reads `check:reading` for it) and `same` (true where the trip record's two images are one in every piece. It is the equality of the record's two lists of digests and tells nothing of the bytes the reads gave: a reader reads `whole` first, and a unit whose `whole` is `torn` is torn whatever `same` states. Where `whole` is the image the hold requires and `same` is true, the unit shows neither a kept write nor a landed one, which is a fault of the exercise's pattern and no torn unit; the check reads `check:held-unit` for it, and a reader of the line tells it by `whole` and this member together from a unit that read torn or as the other image) |
| `read` | the count of the compared pieces, those `settled` counts, that the road gave a read of |
| `touched` | the count of the other pieces due, those the record holds no image of, that the road read whole. The reading is whole only where `read` equals `settled` and `settled` with `touched` equals `due` |
| `neither` | the count of the pieces read whole as neither what they stood as nor an unresolved write's, under a write with no recorded terminal that the profile does not qualify. They fail nothing and are among `unjudged` |
| `failed` | null, or the first piece that read short or as no image the record admits: `write` (the number of the completed write over the piece, or of the later write where none stands under it), `start` and `len` (the piece's place on the device and its extent, the most bytes an image the record admits for it holds) and `given` (the bytes of the piece the road gave; `len` for a piece that read whole with other bytes). For a unit that read as a mix it is the first piece that read as other than it stood. Where the reads fail no piece it is the completed write that the read at a landed hold found lost, stated the same way: the write's number, its piece, and the piece's length as `given`, since the wrapper's read gave the piece whole |
| `unread` | null, or the reason the reads ended ahead of the last piece, or the reason the record did not replay: no `cell-writes` stands; it does not read, passes 256 MiB or opens with no header; it is of another run or cycle; a whole line of it is no line of its table or passes 1 MiB, or its last line with no line feed passes 1 MiB; a write's line names no attach's line ahead of it, names an attach whose line states no facts, or states another `qualified` than the profile derived from its attach's facts gives; a read's line, a `held` line or an `unheld` line has no attach's line ahead of it; a refusal's line names another write than the one stated just ahead of it; a landed hold's line stands where the last write the record states over a byte of its range is of another start or length or has a `completed` or a `refused` line, or where the record states no write over the range; an `armed` line stands elsewhere than first behind the header, or names another instant than the header; a hold's line stands in a record with no `armed` line, or behind a write, stated ahead of the held write with its `completed` line, that the hold's state names ahead of it under the `armed` line's regions, or states the hold of a write that lies elsewhere than its state names its write under those regions; a whole line, or bytes with no line feed, stand behind a whole hold's line; a hold's line or a second `unheld` line stands behind an `unheld` line; a write's, a read's or a hold's line, or an `unheld` line, states a byte past `KESTRIKE_CELL_BYTES`; on the second road it is not the record the first road's report states, or the entry at the name of `cell-trip` is not the one that report found; it states more than 1,048,576 pieces of writes, a write the driver refused not counted, more than 65,536 attaches or more than 1,048,576 write lines, the most the replay retains; a shorter piece lies over a settled one, or over an unresolved write's longer one, at the record's end, with no later whole write over the piece; a later write took a piece out from under an unresolved qualified write that another piece still lies under; an unresolved qualified write of more than one piece over a settled piece shares a piece with another unresolved write, where that piece need not hold what it stood as; or it states no earlier start than the reading's, one more than 64 starts back, or a start between the two entered a tenure or left a tenure record that does not read; or the start record that stands at its writer's ordinal does not read or is not the one its header states; or a start ahead of its writer entered a tenure or left a tenure record that does not read. Where the record replayed and the reads gave no reason of their own, it is the reason the reading read no whole unit of a hold: the entry at the name of `cell-trip` does not read or is no trip record; the trip record stands beside an entry at the name of `cell-trip-pending`, beside that mark moved aside by a removal (an entry `cell-trip-pending.<pid>.aside`), or beside that name or a state directory that does not read, or in a state directory of more entries than the cell's scans admit; the trip record is of another tenure than `cell-writes` states, or states another hold than the record's last line; no `cell-trip` stands beside the hold that the last line of `cell-writes` states; `cell-trip` states other bytes of the held write than that write's line of `cell-writes`; or the pieces of the held unit were not all read. A report that was cut to its readers' bound states the cut here, ahead of the reason its reads ended where they gave one |

A record that settles no piece gives the reading no piece to compare, and leaves a report whose `settled` is
0. Such a report fails neither `check:reading` nor `check:completed-write` where every piece the record
names was read: the record gives the reading no piece to judge. That is so for a record that states no
completed write, and also for one whose completed writes all lie under an unqualified write that failed and
opened their pieces, or under two unresolved writes of differing images, which take their pieces out of the
compared ones; the report's `unjudged` and `overlapped` count those pieces, and `due` and `touched` state
that they were read. A record that names no piece at all is read by neither road for its writes. The held
unit is judged apart: under an instant, a cycle with no `cell-trip` reads `check:held-unit` only where the
record states no hold, and `check:reading` where the record's last line states one; a held
range is read where the record names no write.

The reading reads the unit a hold left by the same road and the same function as the record's pieces. A
piece that the record's plan and the unit both name is read once, at its place in the plan, and both are
judged by that one read; the unit's other pieces are read behind the plan's. The report still keeps two
lists, the kept reads behind its line and the unit's `read`, and the check reads `check:reading` where the
two state other reads of one piece: another count, or another digest at a length both keep.
It takes `cell-trip` only as the hold of the tenure the record states: a trip record that does not read, that
is of another run, cycle, start, start record or instant than the record's header, that states another
hold than the record's last line, which the wrapper appends ahead of it, or that states, for a landed hold,
other bytes of the held write than that write's line of the record, leaves the reading unmade, with the
reason in `unread`. So does a `held` line beside no trip record, and so does a unit whose pieces the road
did not all read; the pieces it did read stay in the report. A piece of the unit that read as other than
its hold requires keeps the owner's road from a second reading, as a failed piece of the completed writes
does. With no trip record beside a record that states no hold the report
states no unit. A piece of the unit reads as `old` where the read gave it whole with the digest of what it
held at the hold, as `new` where it gave the held write's, and as `torn` otherwise; a piece whose read gave
both images, as the read of a piece whose two images are one can, reads as the image its hold requires, and
one whose read was short or gave neither image reads as `torn` whatever its two images are. A kept unit must read whole as old, and a landed one whole as
new: a unit of several pieces is judged piece by piece, and a torn piece, a mix of old and new pieces and
the other image are no way to pass. A landed write has no `completed` line, since its completion never
reached the cache, so the replay holds it as a write with no recorded terminal; the held unit's verdict is
the one that requires its bytes.

## The case check

The case runs the cell's own check and prints:

- one `RESULT` line: the object of the cell's check with its six members, `ok`, `open`, `reason_code`,
  `format_version`, `first_hit_ms` and `refill_s`, with `format_version` as its decimal text, and with the
  cell's seventh member `order` beside a passed return alone: a result that the case's own fact fails holds
  the six;
- the cell's `CLOCK` line as it stands;
- under `event` with an instant, where a report stands, one `READING` line that states the report.

A status other than 0 of the cell's check passes through, and the case then prints no line. The case reads
the two words as the writes record's reader does: an arm's word that is neither `event` nor `control` exits 2
ahead of the cell's check, and so does, under the event arm, an instant's word that neither reader takes,
`root-slot-landed`, and a word of a crash's instant. The check under `event` judges the reading of a cycle
that holds a state of the write path; a crash's instant names none, and read as no instant it would leave
the check with no hold and no reading, the cell's pass standing as an event check's verdict. Under `control`
the case reads no instant's word, so a word that ends a gated `start`
there, by the crash's reader, which knows no arm, ends no `check`. A `cell-writes` of another instant
than the check's word, which a `start` under that word refuses with 2, is judged here: it reads
`check:reading`.

Behind its read of the two words the case opens the state directory by the cell's own rule, under either
arm and with an instant's word or none, and lists five kinds of records through that descriptor:
`cell-armed.<ordinal>`, `cell-instant.<ordinal>`, `cell-reuse.<ordinal>`, `cell-ask.<ordinal>` and
`cell-reuse-attempt.<ordinal>`, which a
crash exercise's commands and an owner that such a command asks leave; the ask stands alone where a start
was cut ahead of its owner's answer, and the reservation of a `reuse` where its pass ended ahead of
its record. Where one stands, the case exits 2 ahead of the
cell's check, so it opens no ledger, refills no key, publishes no report and prints no line, and its
refusal names the
record and `storage::device::spdk::hardware_tests::gated::crash::check`, the case that judges such a
cycle: the rules here know no miss that a recovery owes, and a pass over such a cycle would state nothing
of that recovery. A listing that does not read ends the case with 2 as well: an entry at such a name that
is no regular file, and a name under such a prefix with no ordinal. A word that the case refuses ends it
ahead of this listing, with that word's own refusal, which names no record. A directory that the case
cannot open is left to the cell's check, whose own admission refuses it. The cell's check opens the state
directory itself, so the case lists the five kinds once more from inside that check, in the directory
that the cell's check holds: behind that check's open of the ledger and ahead of its first request. A
record that stands there, or a listing that does not read, ends the case with 2 and no line as well: no
key is refilled and no report is published, also where the first look opened no directory. That no such
record stands shows nothing of
the cycle.

Behind a status of 0 of the cell's check the case itself exits 1, with the reason told:
with nothing printed where the cell's output holds no one `RESULT` line and one `CLOCK` line or its result is
no object with a format version and a verdict, and where a line does not print. The cell's report
`cell-check.<ordinal>` keeps the cell's object.

Under the event `replace` in the event arm the case runs one step more, behind a status of 0 of the cell's
check; [The check of a replace](#the-check-of-a-replace) states it. There the case holds the cell's report
back and publishes `cell-check.<ordinal>` once, behind the step, with the result it prints. The step can end
the case with 1 or 2, with no line and no report.

Under `event` with an instant the case judges the reading for the start the cell
judged, the last start of the state directory, whenever the cell's check ended 0: it replays the record and
reads the reading's fact then, and that fact changes the printed result only where the cell's `ok` is true.
It opens that directory once, ahead of the cell's check, by the
cell's own rule (a directory that is no link, of mode 0700, that the command's user owns), and reads everything
it judges through that one descriptor: the last start, the cell's report `cell-check.<ordinal>`, `cell-reading`,
`cell-writes`, `cell-trip` and the start and tenure records. A path that names another directory behind that open changes
nothing the case reads. The cell's check opens the directory for itself, so the case ties the two in two
ways. First, by what the cell's own invocation was seen to judge: the command hands the cell's check its
two seams, the look for the owner's socket and the connect, each behind one note, and from inside the
invocation the note states the directory that invocation holds, by its device and inode, with its last start
and that start's record by its digest. The case judges a reading only where that is the directory it holds
and the start that stood last there ahead of the cell's check; a check whose seams noted nothing, or two
directories, ties nothing. Second, by what the
cell's check leaves: the held directory's last start is still the one that stood ahead of the cell's check,
and its `cell-check.<ordinal>` there is a file written since, which states the check's run, cycle and that
ordinal with the result the cell printed. That report alone shows only that some check wrote there since
the hold, so it is held beside the note and not in its place. Without both the case judges no reading.
It replays `cell-writes` beside the report, holds the
record's bytes to the digest the report states, and compares the reads the report keeps with that replay's
plan: the report's line is held to the comparison, and no piece is judged by the line's word. Where a fact fails,
the case prints `ok` false with that fact as `reason_code`:

| Code | The fact that fails |
| --- | --- |
| `check:reading` | the state directory is not one the cell's rule admits; the cell's own invocation was not seen, by the note of its seams, to judge the held directory and its last start; the cell's check left no report of the held directory's last start with its printed result since the case opened the directory, as a check that judged another directory or another start does not, or a later start stands there; no report stands; the entry is no report's line; the report is of another run, cycle or start, or does not state the digest of the start record that stands for its start, as a report that another start of the same ordinal left does not; the record did not replay for the reading, or does not replay for the check, or is not, byte for byte, the record the report states the reading replayed, or states another start or count of pieces than the report, or does not replay to the count of the pieces due, the count of pieces under two unresolved writes, the lists of the writes compared whole, of those among them over one image and of those compared by piece, and the profiles the report states, or to its count of unjudged pieces less the pieces it read as neither image, of which it states more than the pieces it read hold under a write the profile does not qualify, or states as failed a piece that is none of the pieces of the replay's plan that it counts read (a report cut to its readers' bound is held to none of these lists and counts, and instead to its failed piece being one the replay has the reading read), or another instant than the check's words name, or a writer that left no start record or no tenure record, or whose start record is not the one the record's header states; the report's file holds no line of kept reads, or the report keeps fewer reads than the pieces the replay has the reading read, or reads that are not of the replay's pieces in their order; its line's counts of the pieces read or its failed piece are not what the comparison of the kept reads with the replay gives, a failed piece that the trip record shows as a completed write lost ahead of a landed hold apart, which reads `check:completed-write`; a kept read is not what a read of its piece leaves, by its digests; a `held` line of the record stands beside no trip record; the report's unit keeps fewer reads than the unit has pieces, or a read that is not what a read of its piece leaves; the kept reads and the unit's reads state other reads of one piece; or neither road gave a read of a piece the reading must read, at the most bytes a write of the record named there |
| `check:completed-write` | by the reads the report keeps, compared with the check's own replay, whatever the report's line states: a piece the reading reads, a settled one or one of a judged unit that no completed write stands under, read short of the longest image the record admits for it; a settled piece read with other bytes than the record admits for it; or a judged unit read as a mix of its two writes' pieces; also where the report passed its readers' bound and was published cut to it with that piece. A piece read whole as neither image under a write with no recorded terminal that the profile does not qualify is no such piece: it is unjudged. And by the trip record the check finds, held to its own replay, whatever the report states: what the read at the hold gave of a piece of a landed unit, at the length of the one completed write that the record states under that piece ahead of the held write, is not that write's digest |
| `check:held-unit` | no `cell-trip` stands, the record states no hold and the report states no unit: the cycle held none, as where the instant's state was not reached or its arming ended; a kept unit did not read whole as it stood at the hold; a landed unit did not read whole as the held write's; or the unit's two images are one in every piece, as where the write's range already held the write's bytes, and so can show neither a kept write nor a landed one: a cycle whose pattern repeats an earlier cycle's bytes over a device that was not cleared between them reads so. The classes are derived again from the reads the report keeps of the unit and the digests of the trip record the check finds, and the report's `pieces` and `whole` are held to them |
| `check:completed-length` | no other fact fails, and a piece of a landed unit stands over one completed write, under no write with no recorded terminal and no failed qualified one, that the record states at a greater length than that piece: the record's digest of that write and the trip record's old image of the piece are of two lengths, so the check did not judge whether that write's bytes stood at the hold, and passes no such cell |

The facts are judged in that order, except that a completed write that the read at a landed hold found lost
is stated ahead of the reading's other facts, where the report is the checked start's and the record replays
for the check, that a piece that failed is stated ahead of a piece that stayed
unread, and that one failure of the completed writes is the held unit's: it reads `check:held-unit` where
the unit does not read as its hold requires and the comparison of the plan with the kept reads fails no
piece, and ends where it ended, once each piece
of the unit is taken as that hold requires, by the digest the trip record states for it. That comparison
is not held to reach the plan's last piece: one that ends ahead of it, at the same read and for the same
reason, still reads `check:held-unit`. A unit over a
settled piece that reads as neither image is such a failure. A piece of the plan is so taken under a
landed hold where no image the record admits for it is longer than the unit's piece there, since the
held write lies over each of them, and under a kept hold only where
every image the record admits for it has the length of the unit's piece there; a settled piece that the
unit covers in part keeps its own read. So a landed unit that reads torn over a shorter completed write
that stood at the hold reads `check:held-unit`. A completed write that was lost under the unit ahead of the
hold, a failed piece that the unit covers in part, and a mix of a qualified write that lies across the
unit's end each keep `check:completed-write`. A kept unit shows such a loss by the medium, which still
holds what the range held at the hold. A landed write lands over it, so the medium shows nothing of the
loss, and the trip record's old image, which the wrapper read at the hold, is what keeps it. The reading
and the check hold that image to the writes the record states ahead of the held write: where they state
one completed write under a piece of the unit, of at most that piece's length and under no later write but a
qualified one that states that write's image again, by its length and its digest, the read at the hold
gave that write's digest over that write's length: a qualified write lands whole or not at all, so such a
rewrite that failed or has no recorded terminal leaves that image either way. A completed write of the
piece's length is held to the piece's digest in `old`, and a shorter completed write is held to the read
at the hold at its own length, the entry of `prefixes` at the piece's offset and the write's length. Where
the digest is another, the write was lost ahead of the hold: the reading states the write's piece as
`failed`, at the write's own length, and the
check reads `check:completed-write`, also where the unit reads whole as the held write's. A piece under
which the record states no such one image, fresh space, a piece under an unresolved write that is not
qualified or that states another image, and a piece
whose completed write is longer than the unit's piece, is held to no old image.
The check does not pass the cell of a piece whose one completed write is longer than the piece: the
record states that write's digest at the write's length and the trip record states no digest of the
read at the hold at that length, so the check did not judge that write, and reads
`check:completed-length` where no other fact fails.
Each piece's old image is told by
what the writes ahead of the held write left at that piece alone: what they left at another piece says
nothing of it, so a fault elsewhere that a write behind the held write's line repairs, as a whole write
over a unit that a shorter write left in part, takes no held piece's image away. The check reads `check:reading` as well where the trip record is none the reading takes, as
stated above, where the report states a unit and no trip record stands or the reverse, and where the
report's unit is not of the trip record that stands or states other classes than its reads give. Where the
cell's `ok` is false, the cell's `reason_code` stands, and the `READING` line still states the held unit.
Under `control`, and with no instant,
the case reads no report and prints the cell's verdict, whatever `cell-reading` holds.

## The returned owner's cases

Three cases of `storage::device::spdk::hardware_tests::gated::commands` run on the host whose volume another
host took over while the volume was detached from it: `returned_start`, its unit's case `returned_owner`, and
`returned_read`. The caller detaches the volume, runs the takeover on the other host, carries that host's
record `cell-successor.<ordinal>` to the first host, and attaches the volume to the first host again. No case
here detaches, attaches or reboots.

`returned_start` takes the place of a further `start` of the cycle, in the first host's own state directory as
its last gated start left it: no `wipe` and no `prepare` stand ahead of it. A mark of an unproven stop of this
boot, or a mappings record of this boot that still stands, wants a reboot of the host ahead of this start, as
ahead of any gated start. The start reads the cell's variables and two more: `KESTRIKE_CELL_RETURNED_AT`, the
byte of the one write, which is the device's byte count less 4096, and `KESTRIKE_CELL_PEER_SUCCESSOR`, the path
of the carried successor's record. The carried record stands outside this host's state directory: a copy there
under the record's own name, `cell-successor.<ordinal>`, counts as the entry of an owner of this host's start of
that ordinal. The start takes no `KESTRIKE_CELL_INSTANT`. Every admitted cache on either host ends
ahead of the device's last block. The caller writes that block with a pattern of its own at the cycle's begin.

Ahead of its launch, and so of its bind, `returned_start` exits 2:

- for a word it cannot take, a byte below `KESTRIKE_CELL_BYTES` or off a block, and a set instant;
- where the successor's record is absent, is not canonical, names another run or cycle, states no takeover or
  a refused open, is of a takeover on a made mark, which the member `detach` with any value shows and a `zone_loop` or
  `writers` other than the played mark's as well, or states no pair as `successor.pair` and `former.pair`, each with `host_id` and `key`;
- where the state directory holds no accepted open of an earlier start of the cycle;
- where the start's own probe of the device fails, or the byte is not the last block of the size it reads;
- where the store check fails. The check reads the saved host-local record and the store under the owner lock.
  It passes where the shard record names this host the owner of the bound volume and every pair that the
  volume record enrolls is the host-local record's. A store that enrolls the other host's pair would send the
  restart into its lineage arm, whose Register and preempt name the other host's key.

The owner repeats the words' rules and the open's with exit 2 ahead of its entry, and the store check under its
own lock ahead of its attach. There it ends as a refused open with the code `returned-store` and hands the
device back.

The owner then runs the gated tenure with one adapter in front of its driver:

1. **The bar.** From the connect to the stop every command of the tenure passes the bar. It passes a Report and
   the one write. It refuses every other reservation command, read and write ahead of the driver and counts
   each. The host identifier's step sends nothing through the bar: the attach sets the identifier in its
   connect and reads it back by Get Features inside the rig's start.
2. **The restart.** The cache's restart reads this host's own copy of the store, which still names it owner,
   and refuses at Report #1. The bar keeps each Report's bytes whole with the readings of `CLOCK_BOOTTIME` and
   `CLOCK_REALTIME` at its completion.
3. **The gate.** The adapter opens the driver's medium gate only where all of these hold: the open was refused
   by the restart's `NotHolding`; no command met the bar; one driver started in the tenure and its loss latch
   reads clear; the identifier of the pair that driver attached under is the saved host-local record's; the
   tenure asked one reservation command, a Report that ended in success; that Report names one registrant,
   which holds a type-2 reservation; that registrant is the successor's pair of the carried record, by key and
   by identifier; and this host's saved pair is that record's former pair. A Report that names a third host
   leaves the gate closed. A gate that stays closed sends no write, and the record states the first condition
   that failed.
4. **The write.** One block goes through a command table over the same driver, behind `admit_medium` with the
   test build's assumed gate for this host's own pair. The block is the device's last by the driver's own
   geometry at the write, or no write goes out. Its bytes are one line that names the run, the cycle, the
   ordinal and both clock readings, repeated over the block. The adapter polls for the terminal for the rig's
   patience, polls once more behind that time, and sends no second write. A terminal that the last poll
   delivers counts, a success among them. A write with no terminal by then leaves its table contained: the
   stop is unproven and the device stays bound, as behind any unproven stop.
5. **The record.** Behind the driver's stop and the owner's parting the owner reads the shard record again,
   builds `cell-returned.<ordinal>`, judges it and publishes it once, synced.

`cell-returned.<ordinal>` is one canonical JSON line: the display text of its parsed value and one line feed.
A member with no value is present as null. Its members: `form`, `run`, `cycle`, `ordinal`, `instance`; `own`,
the saved host-local record's pair as `key` and `host`; `peer`, the carried record's `successor` and `former`
pairs; `attach`, with `starts`, the count of drivers the tenure started, `issues`, the identifier the rig's
driver issues as, read ahead of any start, and `host_id`, the identifier of the pair the started driver
attached under, which its attach compared with the Get Features reading; `tenure`, the shard record's
`generation` and `attempts` `before` and `after` the restart; `open`, with `open`, `reason_code` and `reason`;
`commands`, each reservation command asked with its `command`, `outcome` (`ended`, `barred`, `refused`,
`pending`), raw `status`, `at` and `why`; `barred`, with `reservation` and `medium`, the counts of refused
reservation commands and of refused reads and writes; `report`, where the first command is a Report that
ended in success, with its bytes in hex as `raw`, its instant `at`, its reservation `type`, each registrant's
`cntlid`, `key`, `host` and `holder` as `registrants`, and `parse`, the parse's refusal; `gate`, with `by`,
which names the gate, `opened` and `why`; `capacity`, the device's byte count by the driver's geometry;
`write`, with `byte`, `len`, `line`, `sha256`, `at`, `outcome` (`ended`, `refused`, `outstanding`), raw
`status`, `ended` and `why`; `driver_stopped`; `handed_back`; and `note`. A status holds `nvme`, the raw word,
with its `type` and `code`, or `kernel`. An instant holds `boot_us` and `wall_us`.

A record passes where the open reads `refused` with `Exit::Retire restart::Check::NotHolding`; the tenure
before equals the tenure after; the commands are one Report that ended in success; both counts of `barred` are
0; the Report names one registrant, the type-2 holder, which is `peer.successor`; `own` is `peer.former`;
`attach` holds one start and `own`'s identifier; `instance` is stated; the gate is this build's and opened; the
write is the device's last block, its line and digest are the ones its instant gives, the Report's instant
reads ahead of the write's, and the write ended with the generic status 0x83; and the driver stopped. The
checks of the line, the digest and the instants show that a record agrees with itself. `driver_stopped` is
true where the tenure's stop reads clean and the environment's teardown succeeded.

`handed_back` states whether the owner's own parting handed the device back. It reads false on a sound
cycle: the parting's read of the block node is a read under the successor's reservation, which the device
refuses. The start's release, or the cell's `stop`, hands the device back, as behind any refused gated open.
So a record passes with `handed_back` false, and the owner's own exit is 1 there. An exit of 0 of
`returned_start` judges the record alone. A `stop` behind a returned start exits 1, as behind any refused
open: the last start's end record reads failed and an open record of the cycle stands. The caller confirms
the hand-back by a state directory that holds neither a mappings record nor an entry at `cell-discard`, as
the step `wipe` states, before
it detaches the volume or wipes the state directory. The owner's end record reads failed, as behind any
refused open, whatever the owner's exit.

| Case | Exit 0 | Exit 1 | Exit 2 | Exit 3 |
| --- | --- | --- | --- | --- |
| `returned_owner` | its record passes and its own parting handed the device back | every other end | a refused input | the device served the write, or the write's outcome is unknown |
| `returned_start` | the record of the start it launched reads whole and passes | that start entered no tenure, or its record fails | a refused input, as `start` | that record states a served or an unsettled write, or the start's tenure entered and left no record, one that does not read, or one of another run, cycle or start |
| `returned_read` | the record passes beside the peer's two records | the record fails | a refused input | the record states a served or an unsettled write |

A write is served where it ended with a status of success. It is unsettled where it is outstanding or ended
with no status. A write that ended with any other status than success and the generic 0x83 fails the record
with exit 1 and its status kept. Such a status does not show whether the block changed. Behind an exit of 3 the caller stops the exercise and keeps both hosts. The owner ends with 3
for such a write whatever the judge and the publication answer. `returned_start` and `returned_read` print one
`RETURNED` line with `run`, `cycle`, `ordinal`, `ok`, `served` (true, false, or null for an unsettled write)
and `faults`. `returned_start` reads the record of the ordinal behind the last start it found ahead of its
launch, and exits 1 where another start stands last behind the launch.

`returned_read` reads three variables and no other: `KESTRIKE_CELL_RETURNED`, the path of a record;
`KESTRIKE_CELL_PEER_OPEN`, the path of the peer's open record of its takeover start; and
`KESTRIKE_CELL_PEER_SUCCESSOR`, the path of the peer's record `cell-successor.<ordinal>`. It exits 2 for a
record that is not canonical, that lacks or adds a member, whose write states another outcome than the
three or a status beside `refused` or `outstanding`, or whose stated rows differ from its Report's
bytes. A record that states a served or an unsettled write exits 3 ahead of the read of the peer's two
records. It exits 2 for a peer's open record that is refused or names another run or cycle; and for a
successor's record that is absent, is not canonical, names another run or cycle, states no takeover or a refused open, is
of a takeover on a made mark, states
no pair as
`successor.pair` and `former.pair`, or names another ordinal or session than the peer's open record. It fails
a record whose one registrant is another pair than `successor.pair`, whose `own` is another pair than
`former.pair`, or whose `instance` is another than `former.instance`.

This host reads its own old copy of the store. In the product its restart would refuse at the records, ahead
of any device command. No former owner stayed attached through the takeover. The caller resets this host from
inside right behind the probe in every cycle, so this host's restart always stands behind a boot. The cases
claim nothing for a stop and start of the instance, for a loss of the volume's servers, or for the reservation
of an owner across its own reboot, which this host no longer holds here. The record shows the
holder at Report #1 and a reservation conflict at the write; it shows no holder at the write itself. The
record and its staging name lie inside the 64 entries a start reserves.

## The crash exercise's cases

A crash exercise has four cases of its own, in `storage::device::spdk::hardware_tests::gated::crash`, each
started as the gated cases above are. `fill` is started behind the first `start` to send the cycle's pattern
to the instant that start was armed with, and prints `HELD` and `INSTANT` once the owner's record stands. Beside
an instant of the capture pass it relays none, as "The instants of a capture pass" states.
A `fill` is not retried. A fill writes the cycle's pattern record behind its connection and ahead of its
first act, and a ledger row only behind an acknowledgment, so where that record stands an earlier fill
connected, and the owner may count one acknowledgment more than the ledger holds rows. A `fill` of such a
cycle exits 2 and sends no act of the pattern, whichever fill wrote the record and whatever the kind of
the cycle: the
cell's standing `fill` and this exercise's `fill` refuse it with the same words. Where the ledger already
holds an act, the standing `fill` refuses that ledger first, in the words of that refusal; this exercise's
second `fill`, of a successor, refuses an empty ledger in its own words, that the ledger holds no act of
the first pattern, ahead of its look at the pattern record. A fill that finds the
pattern record of an earlier fill and no act in the ledger is refused also behind a generation change. The
standing `fill` reads the
record ahead of its connection and once more under the ledger's lock behind it, where it finds a record that
another fill wrote meanwhile. The second `fill` of a returned host alone is sent over a standing record, as
"The zone loop's cases" states it.
`kill` is started to end the owner's unit by SIGKILL and to release the device as the cell's stop does.
On a host with no IOMMU a killed tenure stands under the stop mark of its boot, and the release then leaves
the device bound: `kill` prints `CUSTODY` with both facts, exits 0 behind a signalled unit that ended, and
the next bind waits for the host's next boot.
`reuse` is started behind the next `start` to read each filled key and refill the ones that kept their
bytes, until the ranges that the interrupted start's hold recorded are covered. `check` counts a range of
that record as covered only where the ledger holds, under the session of that `reuse`'s own start, the
refill of a key that the record credits: a fill of the key at the version of its fill ahead of it. One such
row keeps a part of the ranges, and a record that states every range covered needs the row of each credited
key. The credited keys are the exact hits whose refill the record counts as acknowledged, and each exact hit
for a record that counts none; a key that the record names as left with no acknowledgment needs no row.
Where one credited key holds two such rows under that session, no key of the record counts, also one with
a single row: no one pass wrote them. The reuse record states in its member `pass` where the ledger stood
around its pass, the ledger's count of rows when the pass took the ledger's lock and its count behind the last
refill that the owner acknowledged, and `check` counts a refill's row between those two alone: `reuse` holds
the lock from the first count to its last row, so a row of the same session outside them is another
command's, a `check` that refilled a key or a fill's stream, and backs no refill of the pass. `reuse`
appends a refill's row behind its acknowledgment and asks for the coverage only
behind that row, so a coverage beside no such row is one that no pass obtained. Its cycle is no result where
no failure stands ahead: a hit with other bytes, a standing `check:1` or `check:2` and a miss of an owed fill
fail the cycle first.

What a verdict of `check` rests on, beside the rules above:

- **A miss that the rules counted stands.** Where `check` counts a miss that fails, from the ledger's rows,
  the sessions of the accepted opens and what each interrupted start's record counts as owed, it prints
  `RESULT` with `check:missed-fill`, or with the standing failure where the cell's verdict failed already, and
  exits 0, whatever else it could not read. The report states `result`, a null `no_result` and, under
  `refused`, what would have withheld the result: a reuse record that does not read or is refused, a coverage
  that no row backs, an instant that was not reached, an interrupted session that left no record, behind
  `late` the rules on the owner's record and the settle record, a settle record or an armed record of the
  judged start that does not read, the reservation of a pass that left no reuse record, a record that counts
  fewer owed acts than its session's rows beside a key that missed above that count, and beside a miss that an
  earlier recovery's reuse recorded a later
  record that was not read. Such a carried miss was judged by its own recovery's records, and it stands
  ahead of each refusal at the judged start. A cycle with no such miss keeps each refusal as before. At a named
  point of the kill the counted miss stands beside the point's own refusal as well, with one exception: where
  the held block removes a version that no invalidation in the ledger asked for, the ledger lacks an act, which
  can have removed the very key that missed, and the cycle stays no result under words that say so. The
  words of a refusal state what the check read and no history that it only suggests: a settle record that
  does not read is named by its own refusal and not as a settle record that was never stated, and a
  reservation beside no reuse record as a missing record and not as a cut.
- **What withholds a pass and no failure.** Some evidence proves no failure and leaves one open: a miss above a
  low number outside the hold at a journal write, a reuse record that names a hit or a miss and is refused or
  states no `pass`, a miss behind clean
  stops alone that no record proves, a reservation beside no reuse record, a start that served and whose open
  record is gone, and a record of keys that an earlier check missed. Where nothing fails, each of
  them gives the cycle no result. Where a rule of the cell fails, `check:3`, `check:4`, `check:open` or another,
  or a counted miss does, that failure stands, and the report names the evidence under `refused`. A reuse
  record that does not read, and the refusal of one that carries the miss of an earlier recovery, still stand
  ahead of every failure of the cell but `check:1` and `check:2`.
- **A check that refilled a key leaves no later pass of its start.** Behind some opens the cell's check
  refills a filled key that missed, and a later read of the key then hits. So ahead of its first refill, under
  the ledger's lock, it writes `cell-missed.<ordinal>`: the run, the cycle, the judged start's ordinal, the
  session of its open and the filled keys that missed. No command of a cycle removes that entry, and every
  case that runs the cell's check follows it. Where an entry stands there as a `check` of the start begins its
  requests, whatever it holds, a refill by an earlier check cannot be excluded. That check refills no key, and
  the rules of the cell read each refill that it leaves out as acknowledged and hit, so a rule that fails there is
  judged as at a first check. They read the hit of a key that the entry names as one of the earlier check's refill,
  also where that check was cut ahead of the refill's row. The rules of the crash check and of the damage step are
  held to the first reads as they came. So a filled key that misses again at the second check's own first read, or
  that an earlier `reuse` missed, fails with `check:missed-fill` as at a first check, and a start of the damage
  step by its own rules. Where nothing fails, a key that the entry names and that is served now among them, and
  where a low number alone excuses a miss, the check exits 1 with no `RESULT` and no report of its own and tells
  the entry's path; the report that an earlier check left stays. Beside a failure the path is told as well, and
  the crash check's report names it under `refused`.
  The entry binds the start of its name alone: a later start of the cycle gets its own verdict. So behind its
  connection and ahead of its first read the check reads the last start again, as a `reuse` does, and where
  another start stands it reads and refills no key, leaves no entry and exits 1. A check that cannot write the
  record refills no key and is judged in the same way, with the write that failed in the place of the entry's path.
  Where no entry stands there the next check reads the same misses.
- **Where the count shows no miss.** The count rests on the rules that place the ledger's rows: two starts
  under one session, a row under a session that no accepted open names, an interrupted start at an instant
  of the capture pass, rows that cannot be placed against a record's acknowledged acts, a clean start that
  shares its session, two counts of missed fills that differ, a ledger that has left its name, and the
  pattern's first act with no row where no record places it. Under one of those the cycle stays no result,
  and so does a cycle that is refused ahead of the rules on a miss. Such a cycle is not silent: the words of
  its refusal count the filled keys that missed at the check's first read and say that no rule could
  attribute them, and the report lists the keys under `missed_unattributed`, so a reader sees that a loss is
  not excluded.
- **Failures that stand beside what does not read.** A reuse record that names a hit with other bytes
  and a miss is judged by its hit first, by the bytes of the ledger that the standing check holds, also
  where the ledger has left its name. A hit with
  other bytes that the judged start's own record names fails the cycle with `check:1` also where the listing
  of the reuse records does not read, with the listing's refusal under `refused`. Behind `late`, a check
  whose scan ended ahead of its report fails the cycle with `check:missed-fill` where a reuse record of the
  cycle carries a miss that fails at the recovery that read it, as it fails the cycle on a hit with other
  bytes, and its report states the count under `missed_carried`. The judged start's own record is one of
  them there: no rule of that start's own check follows such a scan, so the record is judged by its own
  debt, as the record of a start below it is. Such a check tells a reservation beside no reuse record as
  well, and its report of a failure names it under `refused`.
- **Which keys a pass could read.** A reuse record is held to the filled keys of the ledger's rows ahead
  of its first count, the first member of its `pass`: those alone its pass could read. One rule holds them
  at the record's admission and at the charge of its misses, behind an interrupted start and behind none.
  So a record that names a key over a first count of 0 is refused, a miss of a key that a later round
  invalidated is admitted and charged as the pass read it, and a hit of a key whose last row ahead of the
  pass is an invalidation is no read. A key that the `reuse` and the check's first read both missed is judged
  by each read's own rows, fails where one of the two fails, and counts once. Where those rows refuse a record
  that the whole ledger admits, a row behind the count is what admits it, and what the record names is not
  read. A first count that takes in a row of a later session than that of the record's own start is refused
  ahead of the hit and of the miss that the record names: the pass ran ahead of each such row. The
  keys are read from the bytes of the ledger that the standing check holds, so a ledger that has left its
  name changes nothing of them.
- **A refused reuse record.** A record that the check refuses proves neither a hit nor a miss and does not
  show that there was none. Where it names one of the two, the cycle is no result, at the judged start as at a
  start below it, unless a failure stands without the record.
- **One `reuse` for each start.** At its head, ahead of the ledger's opening, `reuse` exits 2 and changes
  no entry where `cell-reuse-attempt.<ordinal>` or `cell-reuse.<ordinal>` of the last start stands. A
  reuse record that stands ends the attempt in the reservation's words, whatever it names, a hit with other
  bytes among them, and whether it reads: no pass runs over a standing record. `reuse` reserves its attempt
  as `cell-reuse-attempt.<ordinal>` under the ledger's lock, behind its dial and its second look at the
  last start and right ahead of its first request, so a `reuse` that ends ahead of its reservation, at a
  refusal, at a dial that fails or at a later start that stands, spends nothing: it
  publishes no reuse record, exits 1 or 2 as its end has it, and can be started again behind the same
  start. A `reuse` over a ledger with no filled key sends nothing either: it dials no owner, reserves
  nothing, publishes no record and exits as a pass that read no key did. A pass whose
  connection says that it wrote no request whole takes its reservation away under the ledger's lock,
  publishes no record and exits 1. An ending behind a written request, and one that the connection does
  not tell from it, keeps the reservation and publishes the record. The order of a `reuse` is its first
  look at both names, then its opening of the ledger, which repairs a torn tail, then its reservation
  under that lock, which refuses where an entry holds the name. Each order of commands in this guide calls `reuse` once behind a start. A pass that
  ended between its reservation and its record, as one that a signal cut does, leaves its reservation and no reuse record. `check` then gives no result (`start N holds the
  reservation of a reuse and no reuse record`), where the pass ran at the judged start and where it ran at
  a start below it, unless a failure stands, which reads with those words under `refused`. Only an absent
  entry at the reuse record's name reads as no record: a lookup of that name that fails otherwise shows
  neither a record nor the lack of one, and is the refusal of that start. A pass at an
  earlier start can have read a miss, or other bytes, of a key that the next owner then serves right, and
  nothing keeps the answer of a pass that left no record.
- **A miss in a tenure that no interruption stands ahead of.** A miss that the reuse record of the
  pattern's own tenure names, or of a tenure behind clean stops alone, is judged by what that pass could
  read: the ledger's rows ahead of the record's own `pass`. A row behind the record's pass charges nothing:
  not a refill by a later `check`, and not the fill of a later open. The miss reads one of two words.
  *A failure:* the key's last act among those rows is a fill under the record's own session, which one
  accepted open of the cycle alone names. The tenure's own owner acknowledged that fill, so the miss fails
  the cycle with `check:missed-fill` and is counted under `missed_carried`, at that start's own `check` and
  at each later one, whatever a later recovery serves; the pattern's first act with no row, where it is an
  invalidation, excuses its key. *No result where nothing fails:* those rows show the key as filled by an earlier session, or
  under a session that two accepted opens name. That is no failure: a later open may rightly load less than
  a clean stop settled, as a cold open does and a warm one under an untrusted reading of the segment clock,
  and the crash check holds no record of that load that it can hold to the ledger, while the rows of two
  opens under one session cannot be told apart. And it is no pass, since the key may have been owed. The
  words name the start, the first such key and the session of its fill. Behind an older
  interruption the misses of such a record are judged by no rule. A record of such a start that names a
  miss and that the check refuses is unread evidence, at the judged start as at a start below it: where
  nothing fails, its cycle is no result. So is the miss of the judged start's own record where the lookup of the start that
  it stands behind fails: the lookup then shows no interrupted start whose rules would judge the miss, and
  its error is the record's.
- **A record that counts fewer owed acts than its session's rows.** The record of an interrupted start, a
  hold's or an answer, counts the acknowledged acts that the start owes. Where that number is strictly below
  the count of the pattern's acts that the start's session has in the ledger, refills left out, `check` counts
  the debt of the cycle twice: once by the number, and once as if each of those acts were owed. A miss that
  fails under the full count and passes under the number is a miss above the number. The ledger's rows are
  read as the read that missed could have met them, so a fill of the key that an invalidation made void, and
  one that came behind the pass, decide nothing. Where there is a miss above the number and nothing else
  fails, `check` counts it, exits 1 and prints no `RESULT`, and the report that it publishes holds a null `result`. Its words
  name the number, the session's rows and each such key. Where a rule of the cell or another miss fails, that
  failure stands, and the same words stand under `refused`. A miss whose fill stands inside the number fails
  the cycle with `check:missed-fill`. A low number with no miss above it changes no verdict and is not named.
  The rule covers a start held at a payload write, one at a named point whose owner left a record, one that
  streamed on behind its answer, one that waited for each act, and one whose session was cut ahead of the
  pattern's end.
  The number can be right and still hide a loss: an owner that serves on behind its answer writes the journal
  record of a later fill, and a recovery that loses that key reads as one that never owed it. An honest cycle
  pays for the rule: where the act above the number was acknowledged and not yet owed at the kill, the cache
  was free to lose it. The check cannot tell that from a loss, and the cycle has to be run again.
  One form is left out, the hold at `suffix-write-outstanding`. The act that is held there is the journal's
  own block, so the number is low by the very thing that the hold does, and `check` has no second witness of
  the journal. There a miss above the number passes and is counted, and one inside it fails. That lets by a
  journal record that was finished beside an owner's number that was wrong. So no result of a start held at a
  journal write supports a claim until a witness apart from the owner's own number is built.
  A start that left no record states no number, and this rule says nothing of it. Two misses are charged by
  nobody under a low number, and the rule names neither. The first is the miss of a fill that left no row,
  where the kill cost the ledger the row of the pattern's next act. The second is the miss of a key that a
  later start refilled: start 1 filled the keys a and b, owes one act and may have sent the invalidation of a;
  start 2 hit and refilled a, answered that it owes nothing, served until the refill was durable and died. A
  refill is no act of the pattern, so the low number of start 2 leaves no act out.
- **The second round of a returned or a control host.** The crash check judges a cycle by the pattern that the
  cell's check used: behind a changed generation that is the former round's acts and a round of higher
  versions behind them. So a miss in the second session is held to that session's own record, as in a first
  round. One act keeps less than that: the act of the second round that has no row in the ledger. A miss of
  its key fails where the act is a fill that the recovery owes and the first round stands whole. In every
  other form, an invalidation that may have been in flight among them, the miss gives no pass.
- **A start that served and whose open record is gone.** Each rule on an interrupted start finds it by its open
  record. Where a sign shows that a start served, no open record stands at its ordinal and nothing fails, `check`
  gives no result, and its words
  name the start or the session and the record that is missing. Three records show that it served: an owner's
  record, a settle record, and a reuse record that states its `pass` and read a key. Behind no other interruption a
  row of the ledger under a session that no accepted open names shows it too. A failure stands, and the report
  names the missing record under `refused`. A start that died ahead of its open and left no row and no owner's
  record, armed or not, and a start whose open was refused change no verdict. Nor does a start with no open record
  whose reuse record states no `pass`, read no key or does not read. An open record that stands and does not read
  ends `check` with exit 2.
- **A reuse record with no `pass`.** A record that states no member `pass` does not say which rows of the
  ledger its pass wrote. Its reader refuses it with words that name the member and say nothing of who
  wrote the record, and its cycle is no result, unless a failure stands without it.
- **What these rules do not give.** The rules read the state directory as it stands while the command runs. No
  command of a cycle removes or renames a record of an earlier start; `wipe` does, and the order of this guide
  keeps it off a `check` that runs. A hand that moves such a record between two reads of one `check` can give
  it two histories; no rule here is held against that.
  Behind a scan that did not finish, a listing of the reuse records or a start's record that does not read
  ends the check with no result, also where one record that does read names a miss or a hit with other bytes.
  Beside such a listing alone, a hit that the scan itself read still fails the cycle. Where the refusal stands ahead of the judgment and no report follows, the printed words name the error and
  the keys that the scan read with other bytes; a hit at a version that a later row superseded is not among
  them and is lost to the cycle. The records stay, so whoever runs the cell reads each reuse record of
  such a cycle by hand ahead of any next run. An error of the directory's sync behind the reservation's link
  spends the start's attempt though no request was sent. A name whose lookup fails with an error other than
  absence reads as refused, and the words may say more of it than the lookup showed. The judgment of a
  record's misses walks the ledger once or twice for each missed key; a cycle of the cell holds at most
  16,777,216 keys, the most that `KESTRIKE_CELL_KEYS` takes, and 2,048 where the word is unset.

`check` is started behind `reuse`. Two cases are named `check`.
`storage::device::spdk::hardware_tests::gated::commands::check`, the case of "The case check" above, judges a
cycle of the exercise above: the reading of its second start under `event` with an instant, and the cell's
verdict under `control` and with no instant.
`storage::device::spdk::hardware_tests::gated::crash::check` judges a crash exercise's cycle: it runs the
cell's check, judges the records of the cycle's interrupted starts and the reuse record, and writes
`cell-check.<ordinal>` anew with more members under the same name and form. `gated::commands::check`
refuses such a cycle: where its state directory holds `cell-armed.<ordinal>`, `cell-instant.<ordinal>`,
`cell-reuse.<ordinal>`, `cell-ask.<ordinal>` or `cell-reuse-attempt.<ordinal>`, it exits 2 and names
`gated::crash::check`, as "The case
check" states. A cycle
that it does not refuse is not shown to be a cycle of the exercise above by that: a crash exercise leaves
those records only as far as it ran, so a verdict takes the right case's
exit 0 and that invocation's `RESULT`. The rule of the instant's word is `gated::commands::check`'s
alone. Under `event`, set or by default, that case judges the reading under a state's word, prints the
cell's verdict with the word unset or empty, and exits 2 for a crash's word and for a word of neither
list; under `control` it reads no instant's word and prints the cell's verdict. `gated::crash::check`
reads no instant's word. It takes each interrupted start's instant
from its `cell-armed.<ordinal>` record under either arm, and reads the last start's armed record where
no start was interrupted. The crash exercise's `fill`
calls the crash exercise's reader by itself, so it refuses a word of the nine with that reader's line, as
"The two words" states for such a command.

On a host with no IOMMU a `kill` leaves the stop mark of its boot and the device bound, and prints `CUSTODY`
with both; the word `next_bind` of that line, the host's next boot, holds until a start has made the proof
below. The next `start` of that boot is admitted: it carries the mark, untouched, through its admission, its
bind step and its read ahead of its launch, reuses the standing binding, and launches its owner. Under the
mark a `start` takes no other step: one that would bind is refused by the mark's standing line, and a
measure, a bind and a release under the mark are refused as before. The owner reads the mark ahead of its
environment, and that read removes the mark only behind the owner's proof that the volume's
controller is quiet while it cannot write memory. The owner makes it under the owner lock and the lock of the
controller's address, ahead of its environment's start, of the first hugepage and of any step that sets bus
mastering, in this order: it holds the PCI pair of the function at the recorded address to the record's pair, and
refuses another function untouched; it reads the host's hugepage counts; it opens the function by its `config` file
alone; it refuses a function whose shape has a function-level reset; it opens the function's device file
through its group, at which the kernel clears bus mastering; it reads the command register, with memory
decoding set and bus mastering clear; it reads the controller's capabilities, configuration and status; where
the enable bit reads set it waits for ready, writes the bit clear and reads the status until ready reads
clear; it reads the configuration and the status again as a proven disable, unchanged, and then the command
register with bus mastering still clear, and behind it the function's Transactions Pending clear; and it closes every descriptor of the function. That proof alone
removes the mark, by its bytes: no word of this guide, no variable and no option does. Each of the two waits
is at most 1000 reads 10 ms apart, and fewer where the controller's own timeout is shorter.

A refused step leaves the mark, nothing mapped and no environment. The owner's line names the step and ends
`reboot the host before the next bind`: the cell then reboots the host, by a platform reset and no kexec,
behind which the mark reads stale and is removed. A function with a function-level reset is refused, and so
is a host whose hugepage overcommit setting, or whose overcommit or surplus count of a size, reads above 0 or
as no count; such a host is refused at every start with no IOMMU, a mark or none: by a reason that starts
with `hugepages` where no mark stands, and under a mark by the mark's line with that reason inside it. A
release under the mark stays refused until a start's owner has made the proof and ended clean.

The proof covers what the controller writes from then on and undoes no write made before it. The stretch at
the kill, from the release of the dead owner's memory to the close of its device file, is closed by an IOMMU
alone, and the hugepage counts bound its harm to the pool that one owner a host maps. That a controller with
live queues completes the disable and then sends nothing rests on the NVMe specification's text on the enable
bit. A cycle whose `kill` ran on such a host and whose next `start` opened shows the proof and the start it
admits; that a killed owner
restarts and serves in one boot there is shown only by an authorized observation of a kill, a supervised
restart and service in that boot.

Beside `streaming` the start, its owner and `fill` read two more variables, which no other instant reads:

| Variable | Value |
| --- | --- |
| `KESTRIKE_CELL_STREAM_ROUNDS` | the rounds of the stream: a whole number above 0, and 20 where unset or empty. One round refills each key whose last row of the pattern is a fill. |
| `KESTRIKE_CELL_STREAM_PACE_MS` | the milliseconds between two refills: a whole number of at most 60000, and 5 where unset or empty. |

The stream's refills count among the tenure's fills at the sizing, which admits the pattern's fills and
invalidations with the refills only up to the slots for retired objects: twice the units of the largest
class and four more, 120 under `verification/measurement/targets/workload-ebs.json`. The default of 20
rounds over the pattern of 32 keys passes that count, and `start` exits 2 for it ahead of its launch. A
cycle of `streaming` sets the rounds so that the pattern's acts and the rounds times the refilled keys
stay at or below the count.

### `settle` and `quiet`

A cycle whose starts carry the instant `late` runs two more cases, `settle` and `quiet` of
`storage::device::spdk::hardware_tests::gated::late_completion`. One cycle of the form `settled` is `wipe`,
`prepare`, `start`, `fill`, the cell's delay on the volume, `reuse`, `settle`, `kill`, `start`, `reuse`,
`quiet`, `check` and `stop`. One cycle of the form `killed` is `wipe`, `prepare`, `start`, `fill`, the delay,
`reuse`, which the cell holds at its line `INSTANT late`, `kill`, the host's reboot, `start`, `reuse`, `quiet`,
`check` and `stop`; it runs no `settle`, and "`reuse` in the form `killed`" below states its first `reuse`.
Both starts take `KESTRIKE_FIS_TIMEOUT_US`, the driver's I/O timeout in microseconds, from 200,000 to
30,000,000, the report threshold of the hardware tests' standing configuration; `late` with no timeout
exits 2. The late rig registers the driver's timeout report, at that timeout for I/O commands and at the
standing 30 s for admin commands, where the standing rig registers none, and it changes nothing else of the
start.

The delay is the cell's act. It writes one line, `DELAY {"start": "<instant>", "latency_ms": N, "end":
"<instant>"}`, into `cell-delay.<run>.<cycle>` of the state directory, each instant as UTC text
`YYYY-MM-DDTHH:MM:SS` with an optional fraction of one to nine digits and `Z`. The two cases read those
instants against the host's wall clock, and one limit on the cell's clock, the command's, bounds their waits.
Neither sends a fill, a get or an invalidation to the owner's channel, or a command to the device. Each holds
the state directory once, ahead of its first read, and exits 2 where the directory cannot be held or its
identity record states another run, cycle or byte count, or a serial that the directory's mappings record
does not name.

`settle` is started behind the first tenure's `reuse`, in the cycle of the form `settled`.
`KESTRIKE_CELL_SETTLE` gives it the cycle's form,
`settled` or `killed`; an unset variable and another word exit 2. It asks the owner of the last start for its
record, through `cell-ask.<ordinal>`, and publishes `cell-settle.<ordinal>`: the form, the number of the ask
it took and the SHA-256 of the record that answered it, to which `check` holds the owner's record.

| Form | What `settle` does |
| --- | --- |
| `settled` | reads the delay's record, waits until the wall clock reads at or past the delay's end, and then asks for the owner's record, again at most every 100 ms, until one names no command outstanding. It prints `SETTLED <record>` |
| `killed` | asks once and prints `ASKED <record>`, whatever the record names outstanding, so that `kill`, a later command, lands inside the delay. It reads no delay record and no wall clock, and no record of the cycle shows where the signal landed |

`settle` exits 2 as well where the state directory lacks the entries it reserves, where the last start was not
armed with `late` and, in the form `settled`, where the delay's record is refused. It exits 1 with no line
where the last start's open record names no session, where no record answers its ask inside the limit or one
answers under another session, where the record it took holds no counts of `late` or names a range, and where
its record or its line cannot be written. In the form `settled` it exits 1 too where the wall clock reads
short of the delay's end at the limit and where a command stays outstanding there. It exits 0 behind its
line.

`settle` keeps its form `killed` as the table states it, and the cycle of the form `killed` does not run it.
`reuse` returns behind its last reply, and a later command's ask arrives behind every write of the tenure, so
the record of such an ask names no write outstanding and `check` reads the cycle as no result.

**`reuse` in the form `killed`.** The first tenure's `reuse` of that cycle is given
`KESTRIKE_CELL_SETTLE=killed`. The word changes a `reuse` only where the last start was armed with `late` and
stands behind no interrupted start: the second tenure's `reuse`, and a `reuse` with the variable unset or
with the word `settled`, runs as every other `reuse` does, publishes no ask and prints no line. A text of
the variable that is neither of the two words ends `reuse` with its usage and exit 2, ahead of its
connection. The first
tenure's `reuse` runs the same pass and asks for the owner's record inside it:

- Ahead of each refill it publishes an ask through `cell-ask.<ordinal>` and waits for no answer. It sends
  the refill, and behind the refill's reply it waits for the record that answers that ask, inside the
  command's limit, read anew for each ask. The owner looks for an ask at most every 10 ms, so it writes its
  record while the refill's write is outstanding.
- It takes the first record that names a payload write or a metadata command outstanding, whatever the
  record counts of the command table's commands, and holds it to the two rules of `settle`: the record keeps
  the counts of `late` and names no range. It then prints two lines, each once, and asks no more:

  ```text
  ASKED <record>
  INSTANT late
  ```

  The cell holds the step at `INSTANT late` and runs `kill` while the pass goes on refilling. No command asks
  that owner behind the taken ask, so the printed record stays the owner's last one, which `check` reads.
- A record that names neither is passed over, and the next refill asks again.

The settle record is written at the pass's end, only behind a cut and only behind the reuse record. A
`reuse` that ended ahead of its reservation sent no request and is no pass: it publishes neither record.

| How the pass ended | What `reuse` does |
| --- | --- |
| a call ended with the channel's report of a channel that ended or broke, which is what the kill leaves, behind the two lines | publishes its reuse record, whose list ends at the key of the cut call, then `cell-settle.<ordinal>` with the form `killed`, the number of the taken ask and the SHA-256 of the taken record, and exits 0 |
| whole, at a call's limit or on another error, behind the two lines | publishes its reuse record and no settle record, says why on the error stream and exits 1: the kill cut nothing, and `check` reads the cycle as no result, since no settle record states its form |
| with no record taken | publishes its reuse record and exits 1. It has printed no line, or `ASKED` alone where the `INSTANT` line could not be written behind it. A pass that meets a hit with other bytes ahead of a take ends as the next row states, with exit 0 |
| at a hit with other bytes | as every `reuse`: it names the key under `other`, writes no settle record and exits 0, and `check` fails the cycle with `check:1` |

An error of either publication takes precedence over the row's own exit: where the reuse record or the
settle record cannot be published, `reuse` exits 1, also in a row that states exit 0, and where the reuse
record cannot be published it publishes no settle record.

It exits 1 as well, behind its reuse record and with no settle record, where an ask cannot be published,
where no record answers one inside its limit or one answers under another session, and where the record it
would take holds no counts of `late` or names a range.

The settle record of this form states that this `reuse` read a record of the owner that names a payload
write or a metadata command outstanding at the taken ask, and that a call of the pass behind it ended with an
error of the channel. It does not show a write in every case, since a metadata command may be a read; it
does not show that the named command was outstanding at the signal, nor that the kill was what ended the
channel.

`quiet` is started behind the second tenure's `reuse`, ahead of `check`. It reads the delay's record, returns
once the wall clock reads at or past the delay's end plus its latency, and prints `QUIET` with the record's
`end_us` and `latency_ms` and with `at_us`, the reading it returned at. It writes no record. It exits 2 where
the delay's record is refused, 1 where a clock cannot be read or the wall clock reads short of that instant at
the limit, and 0 behind its line. Nothing holds the host's clock to the delaying service's, and `quiet`
observes no completion: its return shows the end of no held command.

Behind a start that was armed with `late`, a read that the owner refuses at its integrity check is judged at
its first read: the owner answers it in a form that `reuse` and `check` read as a hit with other bytes, so
`reuse` ends its round there and names the key under `other`, and `check` fails the cycle with `check:1`.
Behind the volume's own second read the object is evicted, and a later get of the key is a miss, which the
rule on a filled key that misses judges. So a key under `missed` in a round behind a round or a check that
named it is that evicted object and no second loss.

## The instants of a capture pass

Five words of `KESTRIKE_CELL_INSTANT` name an instant of a capture pass or of its Publish:

| Word | Where the pass stands |
| --- | --- |
| `walk-done` | The walk ended, and the encode is not dispatched. |
| `unit-written` | A unit that is not the stage's last is written and read back, and the next one is not submitted. A stage holds unit 0 and one unit for every 41 rows, so a membership of one object or more at the pass gives a stage of at least two units, and the hold then stands behind unit 0. A stage of one unit passes the instant by. |
| `units-verified` | Every unit read back equal, and the Publish is not submitted. |
| `publish-submitted` | The store lane holds the Publish, and its store write is not made. |
| `publish-committed` | The Publish's store write committed, and the duties have not adopted its completion. |

This hold is of another kind than the hold of a write. It parks no thread of the owner and waits for no device
write: the pass makes no transition, or the lane's thread waits inside the Publish, and the owner serves reads
and fills. An invalidation that lands while the lane is held and needs its coverage page written is taken and
not acknowledged, since the lane writes that page; one that an acknowledged page write of the tenure covers
already is answered. On the kinds `nvme` and `hdd` a view read renews the serving window, and the duties read no
view while the lane holds the Publish: there a hold at `publish-submitted` or `publish-committed` that outlasts
the window of 10 s has the owner refuse reads and fills until the release. A start that stands behind an earlier
accepted open of its cycle arms no hold.

**The order.** An armed tenure captures as every tenure does until the store names a checkpoint of its session,
which the open record waits for. From then on no pass starts until an ask orders one. An ask is the entry
`cell-ask.<ordinal>`, and its member `order` is `start` or `release`; an ask for the record alone holds no such
member. One `start` has its effect in a tenure, and one pass runs under it. The duties start no pass while the
journal holds nothing behind the current checkpoint, so an order stands until a fill or an invalidation landed.
`release` ends the hold: the pass goes on to its end. It goes behind the hold's record, and one that stood as
the owner began that record is answered and changes nothing. An order has its effect behind the owner's
published answer, so a later record shows it and the answer does not. The answer to a release that the owner takes
states no stage. Where the answer fails, no pass starts and a hold stands to the tenure's end. An owner that is
ending takes no order and leaves it unanswered. Behind the ordered pass's end, published or abandoned, no later
pass starts. No case of this guide sends an order.

**The record.** On the turn of the hold the owner publishes `cell-instant.<ordinal>` with the instant's word and
a null `ask`, and it answers each later ask in the same record. The record of an armed tenure holds the member
`pass`, and every other record holds none:

| Member | Value |
| --- | --- |
| `stage` | `idle` or one of the five words, and null while the pass moves between two of them. Beside an answer it names a point that the pass can have left since, so the hold's record alone, with its null `ask`, shows the pass at the instant. |
| `unit` | beside `unit-written` alone: the stage's units below this index are written and read back |
| `ahead` | the checkpoint that the store named ahead of the ordered pass, by its `slot`, `session`, `capture` and `units` |
| `published` | the checkpoint that the ordered pass committed, null ahead of its commit. At `publish-committed` it is the one that the lane's store write returned. |
| `removal` | an invalidation that the owner took, until an acknowledgment ends a flight of it: its `key`, its `version` and `persisted`. It stays when the wire's own wait of 5 s has ended the flight and `in_flight` reads null, also where the owner acknowledged behind that end. `persisted` is true where the take appended a journal record and the journal's end at that turn lies below the persisted prefix; false does not show the record unwritten. |

A Publish whose store write returned an error holds nothing at `publish-committed`, and the record then does not
show the instant.

**The end.** A kill at a hold leaves the pass where it stands. A clean stop ends a hold of the lane with no
release: at `publish-submitted` its store write is never made, and at `publish-committed` the store names the
new checkpoint and the duties never adopt it.

**The fill.** `fill` takes the start's word and relays nothing for it, so a recipe that waits for its line
`INSTANT` takes none of the five: it sends the pattern and waits until the owner's record counts every
acknowledged act as owed, as it does with no instant. Under `KESTRIKE_CELL_LEAVE=mutation` it sends the acts
ahead of the fill of the last key, and leaves that fill and every act behind it unsent; its line `FILLED` counts
the acts it sent. An unset or empty variable has it send the whole pattern, and another word exits 2, as
`mutation` does beside `streaming`. No other case reads the variable. The pattern that a `fill` sends is one
round, also where the ledger holds a former round's rows.

**The check.** `gated::crash::check` gives no result for a start that stands behind an interruption where one of
the interrupted starts was armed at one of these words, the last one or an earlier one, unless `check:1` or
`check:2` stands ahead of that rule. The other rules of that check read a parked owner.

**The loaded checkpoint.** Ahead of each accepted open, armed or not, a gated owner writes
`cell-loaded.<ordinal>`: the form, the run, the cycle, the ordinal and `checkpoint`, the checkpoint that the
shard record named where the start's warm load took it, by the same four members. It is null for a start that
opened cold or fresh. It states what the load was given and not which slot it read. A gated owner refuses with 2
ahead of its tenure where an entry stands at that name for its own start.

## The point of a crash exercise's kill

A crash exercise names a point of the owner's own writes with `KESTRIKE_CELL_POINT`. The cell sets the
variable on both starts of the cycle and on `fill`, and leaves `KESTRIKE_CELL_INSTANT` unset. The commands
read it under either arm. One cycle is `prepare`, `start`, `fill`, `kill`, the host's restart on a host with
no IOMMU, `start`, `reuse`, `check` and `stop`. `fill` is run until its `INSTANT` line stands on its output,
and `kill` is started then. At eight points the hold comes under an act of the pattern, and `fill` ends
with 0 once the kill ends its channel. At `checkpoint-write` and `checkpoint-landed` the hold comes at the
first write of a checkpoint slot behind the first publication. Where the pattern's acts end ahead of that
write, `fill` has sent every act, waits for the hold, and ends with 0 at its `INSTANT` line, ahead of the
kill; where they do not, the hold comes under an act there too.

| Variable | Value |
| --- | --- |
| `KESTRIKE_CELL_POINT` | unset or empty, or one of `segment-write`, `segment-landed`, `header-write`, `header-landed`, `suffix-write`, `suffix-landed`, `checkpoint-write`, `checkpoint-landed`, `invalidation-write` and `invalidation-landed`. Another word exits 2 with the variable's name and the ten words, and so does a word beside a crash's instant or a state of `KESTRIKE_CELL_INSTANT`, and `checkpoint-write` or `checkpoint-landed` beside [`KESTRIKE_CELL_CEILING`](#the-capture-ceilings-word) in the cycle's first tenure. The check of `gated::commands` exits 2 for a set point under either arm. |

A root slot is no point. The cache writes a root slot at a cold open's RESET or format alone, ahead of the
tenure's first payload write, so no kill behind a publication meets one. `root-slot-write` and
`root-slot-landed` stay words of `KESTRIKE_CELL_INSTANT`.

A cycle is the variable's that armed it. The `armed` line of `cell-writes` states whether a point armed
the hold. A later start or owner that names the other variable than that line states exits 2, though the
word is the same. The check of `gated::commands` under `KESTRIKE_CELL_INSTANT` reads `check:reading` for a
cycle that a point armed: it takes that record as one that does not replay.

**The hold.** A start under a point arms the writes record's hold as a start under a state does: one hold a
tenure, by the recording wrapper, with `cell-writes`, `cell-trip` and the mark as "The hold and the trip
record" states them. A `-write` point keeps its write from the device, and a `-landed` point passes it on
and withholds its completion. The hold of a point waits for a publication. A publication is a write of one
unit inside the delta region that a driver took behind a payload write, with no other write into the delta
region between the two, whose completion states a whole transfer and was handed to the cache: the suffix
block that carries a fill's insert. From the first publication on, the hold takes the first write its point
names among the writes a driver takes behind it:

| Point | The held write |
| --- | --- |
| `segment-write`, `segment-landed` | the first payload write |
| `header-write`, `header-landed` | the first payload write that starts below the payload write before it |
| `suffix-write`, `suffix-landed` | the first write of one unit inside the delta region behind a payload write |
| `checkpoint-write`, `checkpoint-landed` | the first write inside the checkpoint slots, where a write inside the slots completed whole ahead of the first publication |
| `invalidation-write`, `invalidation-landed` | the first write of one unit inside the delta region whose block carries an invalidation's removal |

The record's `armed` line states such a hold with a fourth member, `"behind":"publication"`. A replay holds
the hold to this rule by the record's `write` and `completed` lines in their order, and a record whose hold
has no publication ahead of it does not replay.

An invalidation's point is told by the block and not by the order of the writes. The suffix log has one
block write outstanding at a time and a fill is acknowledged ahead of its block, so a fill's insert can
stand in a block that follows no payload write. The wrapper reads the block it has in hand with the
cache's own decoder and takes it where a record that stands whole in it is a removal whose cause is an
invalidation. A block of inserts alone, a removal of an eviction or an expiry, and bytes that are no delta
block pass on. The trip record of such a hold states `removed`: for each such removal of the block its
`key`, 64 hexadecimal digits, and its `version`. The replay holds this hold to its region and to a
publication ahead of it; the ranges of the blocks that passed ahead of it do not show what they carried.

A fill of a class whose record, header included, is no longer than the shape's buffer, 16,384 bytes by
default, is one write command, which
holds its header. Behind the first publication `segment-*` holds that write where the next fill is of such
a class, and a later segment where it is longer. `header-*` holds only at a fill of more than one write
command, so the pattern needs a key of a longer class behind the first publication: under
`verification/measurement/targets/workload-ebs.json` one class of four is longer.

**The checkpoint's ceiling.** With `KESTRIKE_CELL_CEILING` unset the gated owner captures on a time ceiling of
1 ms into three slots. While no device write of the tenure has strayed, a slot that no record can still name takes
another capture, so captures can go on between the acts of a `fill`. A capture that the ceiling alone makes due
starts only where the suffix log holds a record at or above the cut of the tenure's named checkpoint; where it
holds none, the ceiling starts over with no capture. So a tenure keeps its free slots ahead of its first fill, and
a capture and its publication can still run or start behind its last act. Under `checkpoint-write` and
`checkpoint-landed` the cycle's first tenure captures on a ceiling of one sixteenth of `KESTRIKE_CELL_LIMIT_S`,
10 s at a limit of 160. Its first capture is due at its open, whatever the ceiling. The hold takes the first write
of a checkpoint slot behind the fill's first publication, whenever its capture came due. The
first capture is whole and named ahead of the open: the owner writes its open record only once the store names a
checkpoint of its session, and a warm attach reads the slot the store names. The held write goes to another slot.

**The acknowledgments.** A fill is acknowledged once the owner published it, which does not wait for the
suffix block of its insert. An INVALIDATE is acknowledged once the store acknowledged the write of the
coverage page that carries its entry (`NoAckBeforeAuthoritative` in `crates/kestrike/src/net/owner.rs`),
which does not wait for the suffix block of its removal either: the duties' turn behind the poll that took
the INVALIDATE submits the page write to the store's lane, a later duties' turn adopts its completion and
queues the INVALIDATED, and the poll behind that turn sends it among its replies. A poll's storage tick
submits the removal's block, and a poll picks the block's completion at its head, ahead of its replies. The
ledger keeps what was acknowledged at the kill. On the simulated disk, in one run of each point of a fill
and two of each point of an invalidation:

- at `segment-*` and `header-*` the held fill was unacknowledged; at `suffix-*` it was acknowledged, and
  missed behind `suffix-write`;
- at `invalidation-write` the page write was submitted ahead of the held block and adopted behind the
  park, so the INVALIDATE was unacknowledged. The lane's thread can finish the page write while the owner
  stands parked; the next tenure then reads the entry from the store and answers a miss for the key,
  though the block never reached the device;
- at `invalidation-landed` the page write was adopted ahead of the poll that picked the block's completion,
  and the INVALIDATED it queued was unsent at the hold, so the INVALIDATE was unacknowledged. On a device
  the page write and the block's write race: the INVALIDATE is acknowledged where a poll sent the
  INVALIDATED ahead of the poll that picks the completion, and the ledger states which it was.

The key answered a miss behind both invalidation points, in three runs of each.

**The fill.** `fill` holds the point to the last start's `cell-armed.<ordinal>`, sends the pattern and
waits for `cell-trip`. A `fill` whose point is another than the last start's, or that names a point or
none where the start named none or a point, exits 2 with `KESTRIKE_CELL_POINT` named. Once the trip record stands confirmed and states the last start, by its ordinal and
its start record's digest, and the point, `fill` prints `HELD` with the trip record's line and `INSTANT`
with the point's word. A trip record of another start or point exits 1.

**The check.** `gated::crash::check` judges the cycle. `check:1` and `check:2` of the standing check, and a
hit with other bytes in a reuse record, fail the cycle ahead of every rule below. Else the cycle is no
result, with exit 1, no `RESULT` line and the reason under `no_result` of `cell-check.<ordinal>`, at the
first of these:

- the judged start stands behind no interrupted start, as behind a clean stop;
- `cell-writes` does not replay for the judged start, states a byte past `KESTRIKE_CELL_BYTES`, states
  another start or state than the interrupted
  start and its point, or states a hold that waited for no publication; no `cell-trip` stands, or it is
  unconfirmed, of another tenure than `cell-writes` or of another hold than the record's last line;
- `cell-trip` states one image for the held range ahead of the write and in it: the device held the
  write's bytes ahead of the hold, so the two ends of the write read alike. A placement repeats, and a
  suffix block, a removal's block and a checkpoint unit hold no byte of the seed. So a later cycle on one
  volume takes a fresh volume, or one cleared from unit 9 through the payload range; another seed serves
  the segment and header points alone;
- at an invalidation's point, `cell-trip` states a removal that no INVALIDATE which the ledger shows sent
  asked for: among the pattern's acts up to the first one the ledger lacks, none invalidates that key at
  or above that version;
- the judged open is cold or refused;
- no reuse record of the judged start stands;
- the reuse record counts a key read beyond its exact hits and its misses: the reuse ended on a read
  that the owner answered with neither;
- the ledger holds another count of rows under the judged start's session than the reuse record's exact
  hits, so a refill stands ahead of a hit;
- the reuse read no exact hit.

A key that misses fails nothing: a point's session owes no fill. That holds for the latest interrupted
start alone. A start at a point behind which a later start was interrupted is held to its owner's record
as a start with no point is: where its session holds ledger rows and its owner left no record, the cycle
is no result. The report gains the member `point`:
`word`, `kept`, `start`, `len`, `published` (the count of the publications ahead of the hold), `open`,
`owed` (the keys the reuse read, those whose last ledger row is a fill), `hit`, `missing` and
`invalidated`. At an invalidation's point `invalidated` lists each removal that `cell-trip` states for the
held block: `key` (the pattern's key of the removed bytes, null where the pattern has none), `version` (the
removed version), `acknowledged` (the ledger holds the row of an INVALIDATE of that key at or above that
version) and `answer` (`miss` or `hit`, the check's first read of the key, null where it read none). Where
the INVALIDATE was acknowledged, a hit at a covered version is `check:2`; where it was not, either answer
passes.

A pass shows that a process was killed while the device kept its power, and that the next start opened
warm and answered a recovered key with its bytes. It shows no torn command, no lost device cache and no
power cut.

## The cases on a disk that one host reaches

The gated owner and the crash exercise's commands also run on a local NVMe disk (kind `nvme`) and on an `st1`
volume (kind `hdd`). Seven of their
cases stand in `storage::device::spdk::hardware_tests::cell::binding::kinds`: `gated_prepare`, `gated_start`,
`gated_owner`, `gated_fill`, `gated_kill`, `gated_reuse` and `gated_check`. A cell starts each as it starts the gated cases above, with
the same variables and the three of the kind's own entries:

| Kind | What the cell sets |
| --- | --- |
| a local NVMe disk | `KESTRIKE_CELL_KIND=nvme`, `KESTRIKE_CELL_SERIAL` with the disk's serial and `KESTRIKE_CELL_VOLUME` with the cache's name |
| an `st1` volume | `KESTRIKE_CELL_KIND=hdd` and `KESTRIKE_CELL_VOLUME` with the volume's ID, and no `KESTRIKE_CELL_SERIAL` |

`prepare` exits 2, ahead of any write, for kind `hdd` with a stated serial, a directly attached rotating
disk: these cases run on the two kinds of the table alone. `prepare` and `start` exit 2, ahead of any
write, where `KESTRIKE_CELL_KIND` is unset, as `fill`, `reuse` and `check` do.

**prepare.** For these two kinds `prepare` reads one word more:

| Variable | Value |
| --- | --- |
| `KESTRIKE_CELL_ZONE` | the availability zone of the owner's host, as the instance metadata service names it: 1 to 63 lowercase letters, digits and `-` |

An unset zone and a word outside that form exit 2 ahead of the owner lock, with no entry written. The case
lays three files in the state directory, each of mode 0600 and of the directory's owner, in this order:
`host.key`, 32 bytes of the system's entropy; `assignment`, signed with that key; and the host-local record
`authority`. The assignment names the instance, the volume and the attachment of the three words, the zone,
and the key incarnation of the record's pair, 1. Its issuer, shard, owner, partition and color hold the word
`cell`: the cache's admission compares none of the five. For an `st1` volume the assignment states that the
volume is kept at its instance's end, which the admission asks of a volume that one instance at a time
attaches. The case reads no attachment for that statement, and none of these cases reads the provider's own
value (`DeleteOnTermination`): the cell sets it to false ahead of the run, so that the statement holds. No
exercise here ends the instance, so a value of true changes no row and leaves the statement false. For a local NVMe disk the assignment states nothing of the volume's end, and the admission
asks nothing.

The three files stand under the record's rule. `prepare` writes them only where the local source reports
`authority` absent; beside an `authority` entry it exits 1 and leaves all three as they stood. An `authority`
entry that stands at the record's publish, having taken the name behind that look, is neither replaced nor
written: the entry and its bytes are held, and `prepare` exits 1 with its writes of `host.key` and
`assignment` in place. An entry that takes the name behind the look and leaves it ahead of the publish
refuses nothing. A state directory that the local record's check refuses ahead of the record's write ends
`prepare` with 1 as well, with no record written and those two writes in place. Those two writes are of
the replacing form: each attempts to replace the entry under its name. A write that succeeds replaces a
regular file or a symbolic link there, the link as the link itself. A directory is not replaced: `prepare`
exits 1 at that file, with an earlier write of the two left standing. The record's rule covers neither
name. `authority` is the last of the three writes, so a run that ends between two writes leaves no
`authority`: a `start` is refused `local`, and the next `prepare` writes all three, under a key it draws,
where no other writer changed the directory between. A run that ends inside a write can leave that write's
staging entry. The next `prepare`'s acquisition of the owner lock attempts to sweep a complete staging
entry of the record, `authority.tmp`: a regular file of the command's user under one name that is empty or
holds a whole record. A staging entry that stands behind that acquisition, one the sweep kept or one of
`host.key` or `assignment`, which that acquisition's sweep does not take, ends that `prepare` with 1 at
that file, and `wipe` clears the entry, as behind every exit of 1. A key that the entropy source does not
give exits 1 with no entry written.

The line `AUTHORITY` carries two members more: `zone`, and `delete_on_termination`, which reads
`false, stated and not read` for an `st1` volume and `unstated` for a local NVMe disk.

On kind `ebs`, the gated case `prepare` lays the one record `authority` and reads no zone. The shipped owner of
the measuring cell reads all three files on that kind as well: `gated_prepare`, and `kestrike-measure
kinds-prepare` with it, take `KESTRIKE_CELL_KIND=ebs` with the volume's ID and the zone, and lay the three with
the statement that the volume is kept at its instance's end.

`stop` is the kinds' own case of `storage::device::spdk::hardware_tests::cell::binding::kinds`.
One cycle is `wipe`, `prepare`, `start`, `fill`, `kill`, the host's restart where `kill` printed `CUSTODY`,
`start`, `reuse`, `check` and `stop`. The crash's word is one of the three instants of
`KESTRIKE_CELL_INSTANT` that `fill` relays or a point of `KESTRIKE_CELL_POINT`, set as "The crash exercise's cases" and "The
point of a crash exercise's kill" state; `start` takes the five of "The instants of a capture pass" too, which
states how the check rules such a cycle. The ninth instant, `late`, runs on no such disk: it counts against
`KESTRIKE_FIS_TIMEOUT_US`, and a start under that timeout is refused there with `io-timeout`, since the cache's
own connect starts the driver of a disk that one host reaches. A word of a state of the write path exits 2 at `start` and at
`owner`: those states are read on the network disk alone.

**A start behind a stop.** `stop` gives the disk back to the kernel's driver, which makes the disk's block
node anew, and the host's device manager holds that node open while it reads it. A `start` whose bind finds
the node open exits 1 with `cell: bind: identity: in-use device=<node>`, ahead of the driver's move. The
cell runs a `start` behind a `stop` once the device manager's event queue is empty (`udevadm settle`) and
no process holds the node open.

**The owner.** The shard record states the reach that the bound device's identity gives: the owner seeds
it so in an empty store and refuses a carried record of another reach ahead of its sequence. A tenure
whose mappings record does not read ends refused with the code `binding`, ahead of the store. The tenure
runs the cache's single-reach sequences: it sends no reservation command, holds the hold record and the
enrollment, and opens its serving window by an acknowledged read of the shard record, which each view
read renews. Each case holds the kind's label on its thread, so the device's own answers decide the
supply rows S1 and S2.

**The shape.** The owner opens the disk with the attach shape of the host plan for the kind, with no rate
stated; the row of `hdd` below is that plan's. On a
thread that holds the kind's label, the start's check ahead of its launch and the owner's tenure both take
that shape for the rig's shape record:

| Kind | Read operations | Read commands | Read-ahead | Buffer bytes | Table depth | Metadata commands | Write join |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `nvme` | 168 | 168 | 1 | 131,072 | 192 | 1 | 131,072 |
| `hdd` | 8 | 8 | 0 | 262,144 | 48 | 1 | 262,144 |

The arena's pools, the storage, the table's depth and the endpoint follow the record. The layout reads no
member of the shape, so a hold is armed by the regions that the same workload gives under the cell's
default shape. On kind `ebs` no thread holds a label, and the shape stays the cell's: 4 read commands, no
read-ahead, 16,384-byte buffers, a table depth of 8 and one metadata command.

**The connect.** On these two kinds the owner admits and connects through the cache. Its incarnation takes
the locked mappings entry with `admit_fresh` as the fresh sequence's admission step. Ahead of the sequence's
bump that step reads `host.key`, `assignment`, the mappings and the local record from the locked state
directory, and asks the instance metadata service for the instance and the zone. An assignment of another
instance, volume or zone, a missing `host.key` or `assignment`, and a record of another binding or key
incarnation end the start with no bump and no device command: the open record reads refused
`Exit::Rerun Unactivated`, and the owner's unit states the admission's refusal in a line
`measure: admission:`, as `Authority(Volume)` for an assignment of another volume and
`Authority(Assignment(Length))` for a missing one.

A start in the role `Fresh` hands the admission that the fencer kept to `connect_single_fresh`. A start in
the role `Restart` hands the local record, the reach of the shard record as the incarnation read it and the
entry that the fencer was built from to `connect_single_restart`; it reads neither `host.key` nor
`assignment`. The rig registers its arena and hands the connect the registration unmapped, and the connect
maps and verifies it and enables the reservation commands. The registration goes into the rig ahead of any
stop, and the driver stands under the rig's cap and the writes record. The connector answers the fencer
with the comparison that the cache's connect returned.

A refused attach that leaves no controller attached ends the open refused with the attach's refusal as its
code and its reason: the rig unregisters the arena, and the start does not read `rig-unstopped`. A driver
that comes back unready is stopped by the rig's stop, and the open reads `controller` or the name of the
readiness step that failed.

A connect that leaves a controller attached parks its thread inside the cache's connect and does not
return. The owner then writes no open record. The start waits `KESTRIKE_CELL_LIMIT_S`, seconds of
`CLOCK_MONOTONIC` that it counts from its launch of the owner's unit, ends as a failed start and stops the
unit. With no IOMMU the device stays bound under the stop mark of its boot, as behind a `kill` on such a
host; with one, the start releases it behind the unit's end.

**The shape's check.** The rig keeps the fixture gate, which the test build alone compiles, and runs the
cache's public check itself: behind either connect it calls `AttachShape::admit_granted` over the tenure's
storage, the arena and the table's depth. A refusal stops the driver through the rig's stop and ends the
open refused as `attach-shape`, with the refusal as its reason: `Departs { member: ReadOps, held: 4, shape: 8 }`
for a rig that kept the cell's default shape.

On both roles the tenure matches the local record with the locked mappings in its preflight, by instance
and volume, and its connector compares the locked entry with the one the fencer kept. What the rig still
plays in the cache's place on these kinds is the attachment listing, the gate, which is the fixture's, and
the store, which is the soak store of the state directory.

**What a start states.** The record of a start, `cell-gated.<ordinal>`, keeps its fifteen members and
states under `played` what the harness played in the cache's place. An adapter whose restart took its
driver from the rig's own bind adds `restart-attach` there, at the write behind its accepted open. On a
device the restart connects through the cache, so the record of a restart whose open was accepted states
`attachment-listing` alone. The record of a restart whose open was refused, or whose owner ended ahead of
that write, states nothing of the attach. A record written ahead of this word states none either: its
restart took the rig's bind. The fifteen members are form 3 of the record: form 2 holds the first thirteen
and form 1 the first twelve, and `check` reads a record of each form by that form's count.

The thirteenth member, `queue`, states the queue pairs of the start's driver: `pairs_requested`, the
pairs that the row of the driver's kind asks (2 on `nvme`, 1 on `ebs` and `hdd`), which is what the
fresh admission and the restart's attach ask of the device; `pairs`, the pairs the controller granted;
and `entries` and `commands`, the entries of one pair and the commands it holds. It is null in a record
written ahead of the tenure's connect and over a driver that states no grant, and each write behind a
connect states the grant of the tenure's latest driver, so the record of an accepted open, of a kill
behind it and of a clean stop states it. A start that is granted one pair of the two it asks attaches,
serves over that one pair and states `"pairs_requested":2,"pairs":1`; it refuses nothing for the grant,
as the owner's own start does, and the measuring cell alone refuses such a grant, under `queue-pairs`.

The last two members are `ceiling_ns` and `recovery`, which
[The capture ceiling's word](#the-capture-ceilings-word) states.

Ahead of its tenure the owner of such a disk writes one line to its unit's error stream, `cell: CONNECT`
and a JSON object: the run, the cycle, the ordinal, `"connector":"product"`, the kind, the PCI pair and the
serial of the mapped entry, the seven members of the shape under `shape`, `"sizing":"carried"`, which says
that the rig's own sizing carried that shape ahead of the bind, `fills_in_flight`, the PUTs the tenure holds
in flight, and `log_blocks`: the delta blocks of the
layout that the owner sizes, the prefix's units less the root area, the activation record and the
checkpoint slots.

**The points on `hdd`.** The kind's buffer holds 262,144 bytes and the largest class of
`verification/measurement/targets/workload-hdd.json` 241,011, so each fill is one write command that
carries its header. No fill takes a second command, and `header-write` and `header-landed` hold at no
write: a cycle of kind `hdd` runs the other eight points. On `nvme`, whose buffer holds 131,072 bytes, a
fill of that class takes two commands, and all ten points hold.

One switch that only a test build and a lab build of the measuring program set stands under the attach of these cases. Supply row S4 is selected
for both kinds in every build, and `serves_kind` answers for a single-reach kind only in the crate's tests and in
a lab build of the measuring program (the feature `measure` and the lab cfg together), on a thread that holds the kind's label (`assume_label`): a shipped build's serving admission
accepts neither kind, and of the shipped programs the soak run alone attaches the two under an
authority, by its own rule (`soaks_kind`). The create of a single-reach shard record takes no
switch: the store client's create writes such a record at generation 1 in every build
(`ShardRecord::creatable`).

**The process record.** `owner` writes `cell-process.<ordinal>` at its entry, ahead of its tenure: one
line with the form, the run, the cycle, the ordinal, the boot ID, its process ID and its start time, the
22nd field of `/proc/self/stat`. A record that stands at that name ends the owner with 2.

**kill.** `kill` ends the one process that the record of the cycle's live unit names. It reads the
unit's main process from the service manager, the unit's `MainPID`, and holds the record's process ID to
it. It opens a descriptor of that process ID, holds the process to the record's boot ID and start time,
sends SIGKILL through the descriptor and waits on the descriptor for the process's end. It sends no
signal to a unit, to a group or by a bare process ID. It then prints, in order:

- `PROCESS` with the unit, the process ID, the start time, `"signal":"SIGKILL"` and `wait_status`: the
  status the kernel reports of the ended process while its parent has not collected it, 9 for SIGKILL, or
  `null` once the service manager collected it. A `null` status proves no signal: it says that the process
  ended and that its status was collected ahead of the read, as it is where the owner was ending by
  itself as the signal went out. A cycle that counts a kill takes the status 9;
- `KILL`, as the crash exercise's `kill` prints it, behind a status of 9 alone;
- `RELEASE`, as the same `kill` prints it, behind every status, once the device's release has run;
- `CUSTODY` as its last line where the device stays bound under this boot's stop mark, with
  `"next_bind":"the host's next boot"`.

It exits 2, with no signal sent, for a record that is missing, of another form, run,
cycle, ordinal or boot, with other members or other text than its one line, for a unit whose `MainPID`
is unread, zero or another number than the record's process ID, for a process ID that names
no process, for a process of another start time than the record's, and for a process that the same read of
its `stat` file shows ended by itself, in state `Z` or `X`. Where one unit of the cycle is refused so and
another took the signal, the command prints `KILL` for the unit that took it and exits 1, since the refused
unit is a cut; the exits 3 and 4 below stand ahead of that 1. It exits 1 where the process
outlives the limit behind the signal. It exits 3, with `PROCESS` and no `KILL`, where the process took the
signal while it was ending by itself: the low seven bits of its wait status then name another signal than 9,
as 6 or 134 for an abort, or no signal, for an owner that exited. It exits 4, with `PROCESS` and no `KILL`, where the wait status reads `null`:
no status shows which signal ended the process, and the cell runs the cycle again.

`KESTRIKE_CELL_LIMIT_S` on `kill` bounds each of its two waits: the unit's end and the release. On a host
with no IOMMU the device's kernel node does not return behind a kill, and the release waits one whole
limit for it. `kill` admits a limit from 1; the floor of 160 is `start`'s and the owner's. A cell that
sets `KESTRIKE_CELL_LIMIT_S=30` on its `kill` step alone waits 30 s there in place of 160.

**Behind the restart.** The next `start` binds the disk as the kinds' own `start` does and launches the
owner with no further act: the stop mark is of the earlier boot, and the hold record, the enrollment and
the local record of the killed tenure are what the restart sequence reads.

**fill, reuse and check.** Each of the three holds the words that the cell states to the cycle's records
ahead of its first request, and exits 2 on a difference: `KESTRIKE_CELL_KIND` is stated, the stated
serial is the identity record's, and the kind, the cache's name or volume ID, the serial and the PCI pair
are those of the mappings record that the cycle's `start` wrote. An identity record or a mappings record
that does not read refuses the command. Where no mappings record stands, the three hold the kind and the
identity record's serial, and go on where the last start gave the device back: its open record reads
refused, or its end record stands. The command then judges that start by its own rules. Behind a refused
recovery `reuse` exits 1, and `check` reads `check:open` in a cycle with no kill at a point; behind a kill
at a point it withholds its result, exits 1 and names the reason. Behind an accepted open whose owner has
ended, `check` exits 1 and names that end. A cycle with no mappings record whose last start still holds the
device, and an open or an end record that does not read, exit 2. The three also exit 2 where the record of
the last start states `restart-attach` among its plays: a restart of these cases attaches through the cache.

A pass shows that a process was killed while the device kept its power. It shows no torn command, no lost
device cache and no power cut.

### The zone loop's cases

The six exercises of a disk that one host reaches run with the product's zone loop as the caller of the
generation change. The loop runs inside this test executable, in the process of the case `gated_loop`, behind
the end of one owner's unit and ahead of the next `start`. Three cases stand beside the seven above:
`gated_loop`, `gated_blank` and `gated_return`. Each takes the cell's variables and the four words of
`prepare`, and each names one disk by them: `KESTRIKE_CELL_DEVICE`, `KESTRIKE_CELL_KIND`,
`KESTRIKE_CELL_SERIAL` for `nvme`, `KESTRIKE_CELL_VOLUME`, `KESTRIKE_CELL_INSTANCE`,
`KESTRIKE_CELL_ATTACHMENT` and `KESTRIKE_CELL_ZONE`. Each exits 2 beside an active unit of the cycle and
beside a held owner lock, ahead of any read of the store.

**The status record.** The duties of a gated owner publish a status each second. A thread of its own writes
the last one it took to `cell-status.<ordinal>`, so the owner's turn waits for no file: one line with the
form, the run, the cycle, the ordinal, `ended`, `entry` and `status`, the hexadecimal bytes of
`encode_status`. `entry` states whether the status holds the owner's entry of its volume: a status ahead of
the serve holds none. `ended` is true for the status that the owner left behind its tenure alone: a stopped
owner's, which reads `Serving`, and a parked one's parked entry. A killed owner leaves the last status whose
write finished, with `ended` false: the kill can lose a queued write and one under way, with no line on the
error stream, and an owner that is held at an instant publishes none while it is held. A write that fails is
told on the unit's error stream.

**loop.** `gated_loop` names the host's second disk, which a person has read blank. It reads four words more:

| Variable | Value |
| --- | --- |
| `KESTRIKE_CELL_EVENT` | `replace` where the loop has to move the shard, and unset where it has to move nothing |
| `KESTRIKE_CELL_REPORTS` | unset or `period`: a report is sealed in each report period; `one`: one report is sealed and none follows, as from a host that is cut off |
| `KESTRIKE_CELL_SIBLING` | the run and the cycle of the sibling with no loss, as text |
| `KESTRIKE_CELL_OTHER_VOLUME` | the cache's name of the volume whose label the parked disk carries, set where the owner's entry reads `OtherDevice` and there alone |

`KESTRIKE_CELL_SIBLING` is required. `KESTRIKE_CELL_SIBLING` and `KESTRIKE_CELL_OTHER_VOLUME` are the caller's
statements: the owner's entry reads `OtherDevice` and names no volume.

The case decodes the status of the last start. Where the host's agent admits the owner's entry of that status
(`Agent::own_entry`), the case seals it into host reports with the phase and the exit label of the status. The
entry's other members stay as published. An agent drops an entry that is older than three status periods
unless its owner parked, and the case seals the same entry through the whole run. The host part states the
instance, the build's era and one free recovery slot. The directory holds one zone, one host, one shard and
the second disk. The instance listing shows the instance running with passed checks. The volume listing shows
both `st1` volumes in use with their bytes, and shows nothing for a local NVMe disk, which no provider lists.
The two listings, the host part, the entry's age, the directory and the gate of the loop's writes are
stand-ins, and so are the control plane, the provider, the attacher and the request sink: a replacement of
these kinds calls none of the last four, and one call fails the row. The row names all ten under `stand_ins`.

On `nvme` the second disk can be the disk that parked in the slot, under a cache name of its own and with a
root area that reads blank. It is never the former disk.

The loop surveys every 10 seconds. It stops one survey behind the first that reads the shard on another
volume, or at 43 surveys, 420 seconds. A cold replacement takes 36 surveys, 350 seconds, since the loop holds
a parked entry under a committed label for a dwell of 300 seconds. A survey is whole where both listings, the
census and the shard's records were read, the loop refused no report and the report it holds carries the
owner's entry and no other.

The case prints one line `LOOP` and lodges the same object as `cell-loop.<ordinal>` under the last start's
ordinal, once behind a start. The row holds the caller, the form of the evidence, the sealed entry, whether it
is the owner's last status, the disk by serial and slot, the second disk, the tenure and the store's record
versions ahead of the run and behind it, the reports, the surveys with the count of whole ones, the interval
on `CLOCK_BOOTTIME`, the dwell, the bound of the tenure's log beside its length in delta blocks, the calls of
the stand-ins, the kept root area, the sibling and what the row does not show. `dwell` holds three readings of
`CLOCK_BOOTTIME`: `parked_us`, the first whole survey that read the parked entry while the shard stood on the
former disk; `began_us`, the survey behind which the loop made its first write of the change; and `moved_us`,
the first whole survey that read the shard on the second disk. `survey_read` is the shard record that this
last survey read: the active volume, the generation, the owner and the attempts. `tenure` and `versions` come
from the case's own reads of the store on both sides of the run. `ok` is true in two cases:

- under `replace`, where the shard names the second disk at the next generation, the displaced volume is
  retired, `moved_us` was read and `began_us` stands 300 seconds or more behind `parked_us`;
- with no event, where every version stands as it stood, the loop discarded no act and more than 30 surveys
  were whole.

Behind the row, and where it passes under `replace`, the case lays the second disk's records: the assignment,
signed with the key that stands, the host-local record, `cell-generation.<ordinal>` under the next start's
ordinal and, last, the identity record. The generation record states no span for the parked open. A row with
`ok` true states the move, and a failure behind it can leave the second disk's records in part: the identity
record then names another disk, and the next `start` is refused.

The case exits 0 behind `ok` and 1 behind a row that fails. It exits 2, with no row and ahead of its first
survey, for:

- a missing status record, a status with no entry that the host's agent admits, under `replace` an entry that is
  no parked one of a blank or another disk, a last start with no start or
  open record, and an end record beside a status whose `ended` is false;
- a seed or a key count other than the last start's;
- a `KESTRIKE_CELL_OTHER_VOLUME` that is set beside another entry than `OtherDevice`, or unset beside one;
- a second disk that is the former one, is no block device of the stated name and serial, is smaller than the
  cell's bytes, stands active in the store already, or has a root area with a byte other than zero;
- a standing row, generation record or replacement receipt, and an entry at the staging name of a record the
  case writes;
- under `replace`, a device that is not handed back, a missing intent record on `nvme` and a missing root
  record on `st1`.

**blank.** `gated_blank` runs on an `st1` volume alone, whose serial is its volume ID, so that no other volume
can stand under its name. Behind a clean stop it opens the volume's block node once, holds the opened file to
the namespace's numbers and the serial, and reads the root area, the first 32,768 bytes. It keeps them in
`cell-root.<ordinal>`, writes zeros over the area through the same open file and reads them back from the
device. It prints one line `ROOT` with the serial, the count of bytes, their digest and `zeroed`, and exits 0.
Where the write fails, or the record no longer holds the bytes behind it, the case writes the bytes back, says
whether that write succeeded and exits 1. The next `start` opens the volume under its own name and its owner
parks with a blank device.

**return.** `gated_return` names the former disk. Behind the successor's clean stop it writes the kept root
area back on an `st1` volume, over an area that reads blank and through one open file as `gated_blank` does,
and then the assignment and the host-local record of that disk. It prints one line `RESTORED`, publishes the
same object as `cell-restored.<ordinal>` and exits 0. The `start` that follows runs under
`KESTRIKE_CELL_EVENT=return` and replaces the identity record.

Both cases exit 2, ahead of any write, behind a last start that is not a clean stop of the gated owner, beside a
device that is not handed back, for a stated instance that is not this host, and where the block node is not the
stated disk's. `gated_blank` exits 2 as well for another disk than the identity record's, for a standing root or
generation record and for an area that reads blank already. `gated_return` exits 2 where the last start is not
the successor's at the generation record's generation, where the passing `cell-loop` record of the change names
another former disk or another cache name for it, where the root record is not of the former disk's last accepted
start, and for an area that is not blank.

`KESTRIKE_CELL_LIMIT_S` bounds the read of a root area in each of the three cases. The write has no bound: the
case holds the owner lock until the kernel answers it.

**A step that fails.** An exit of 2 of the three cases is a refusal ahead of the case's first write to the
disk and of the loop's first survey. An exit of 1, and a case that was ended from outside, leaves the outcome
open: the root area, the store or the records can hold a part of the step. A person waits until the case's
process has ended, runs none of the three again and takes no later step of the cycle. The next cycle begins at
`wipe`, which removes `cell-root.<ordinal>`: a person who needs the former volume's root area copies that
record out of the state directory first.

**The six exercises.** Each stands beside a sibling with no loss on the same disk.

| Exercise | Steps behind `wipe`, `prepare` and the first `start` |
| --- | --- |
| a restart | `fill`, `stop`, `loop`, `start`, `check`, `stop` |
| an interrupted write | `fill` at an instant, `kill`, `loop`, `start`, `reuse`, `check`, `stop` |
| a host that is cut off | `fill`, `stop`, `loop` with `KESTRIKE_CELL_REPORTS=one`, `start`, `check`, `stop` |
| a cold replacement | `fill`, `stop`, on `st1` `blank`, `start` on the blank disk, which exits 1, `loop`, `start` on the second disk, `check`, `stop` |
| the old device back | the replacement with a second `fill` in place of `check`, `stop`, `return`, `start` on the former disk, which exits 1, `check` |
| an acknowledged invalidation and the old owner | the same steps as the old device back, read for the second `fill`, which acknowledges the pattern's invalidations at the next generation, and for the former disk's `start`, which opens no listener: its `check` finds no owner and counts no answered GET |

- **The event.** `loop`, the `start` on the blank disk, the second `fill` and the `check` of the second disk
  run under `KESTRIKE_CELL_EVENT=replace`; the `start` and the `check` of the former disk run under `return`;
  every other step runs with no event. A `check` with no event publishes its report, and a later `check` of
  the same start under `replace` then exits 2.
- **The second `fill`.** Ahead of its first act it lodges `cell-second-fill.<ordinal>`. A
  `fill` beside that record exits 2, since the owner may hold an act that the ledger lacks, and so does one whose
  ledger holds no act of the first pattern.
- **The disk.** The `start` on the blank disk keeps the former disk's `KESTRIKE_CELL_VOLUME`. `loop`, the
  `start` behind it, the second `fill` and that `check` name the second disk, on `nvme` by another cache name
  than the former's. `return` and each step behind it name the former disk again.
- **The interrupted write.** The first `start` and its `fill` carry the same word of `KESTRIKE_CELL_INSTANT`
  or of `KESTRIKE_CELL_POINT`. That `fill` starts once `cell-status.<ordinal>` of the start reads
  `"entry":true`: behind a kill ahead of it `loop` exits 2. `kill` runs once `fill` printed `INSTANT`: a
  `fill` at a held instant ends only behind the kill. A cycle counts where `kill` exits 0. Where `kill`
  printed `CUSTODY`, the next `start` follows the rule of "The crash exercise's cases".
- **The `start` that exits 1.** It counts where its open record reads refused with the code of the row, and a
  `start` that failed at its bind leaves no open record.
- **The sibling.** The first three rows lose no device. The sibling of each runs the row's steps under
  `KESTRIKE_CELL_ARM=control`, with `stop` in place of `kill` and with a report in each period. The sibling of
  the cold replacement runs `fill`, `stop`, `loop` with no event, `start` on the first disk, `check` and
  `stop`. With no generation change a second `fill` and a `return` exit 2, so the sibling of the last two rows
  runs one more `stop` and `start` on the first disk ahead of its `check`. `KESTRIKE_CELL_ARM=control` drops
  the event's rule from `check` alone: `blank`, `return` and a `loop` under `replace` change the disk and the
  store under either arm.

On `nvme` the blank disk is another disk in the slot. Its `start` runs under `KESTRIKE_CELL_EVENT=replace`
with the first disk's cache name and the other disk's serial, and records the former disk in
`cell-intent.<ordinal>`. The first open of the second disk waits 20 seconds of its owner's clock behind the
fence (`GENERATION_WAIT_US`), since the record of the new generation holds no label. Each span that a `check`
counts from that start, `first_hit_ms` and `refill_s` among them, holds that wait.

A `check` under `replace` passes a first open refused `MetadataOutcome::BlankDevice`, and
`MetadataOutcome::OtherDevice` where the generation record names the other volume. It does not read whose
label the disk carries. A `check` of a returned disk passes the one code that `RETIRED` in `cell/returned.rs`
states, `Exit::Retired`. A returned `nvme` disk and a returned `st1` volume each gave it.

## The step replace

The exercise `replacement` on a volume that several hosts can reach runs one cycle over two volumes of one
host, A and B: `wipe`, `prepare`, `start`, `fill`, `stop`, `replace`, `start`, `check`, `stop` and `release`.
`replace` runs the case `storage::device::spdk::hardware_tests::gated::commands::replace` once in a cycle,
behind a `stop` that ended with 0 and ahead of the second `start`. It moves the shard from A to B in the soak
store by the product's own replacement steps, and then lays the state directory's records for B. The second
`start` runs with the first start's words and B's block node in `KESTRIKE_CELL_DEVICE`; it reads the role
`Fresh` and opens B cold at the next generation by the product's fresh sequence.

The case reads the cell's variables `KESTRIKE_CELL_RUN`, `KESTRIKE_CELL_CYCLE`, `KESTRIKE_CELL_DEVICE` (B's
block node), `KESTRIKE_CELL_BYTES`, `KESTRIKE_CELL_STATE`, `KESTRIKE_CELL_LIMIT_S` and
`KESTRIKE_CELL_WC_MANIFEST`, `KESTRIKE_CELL_EVENT`, which reads `replace`, and the three words of `prepare`:
`KESTRIKE_CELL_INSTANCE`, `KESTRIKE_CELL_VOLUME` (B's volume ID) and `KESTRIKE_CELL_ATTACHMENT` (B's
attachment ID).

The cell supplies B attached to the owner host's instance alone, on the kernel's driver, with no registrant
and a root area of zero bytes. A registrant of another pair than the gate fixture's refuses B's open behind
the bump with `Exit::Retire fresh::Check::Acquire`. The cell's `release` at the cycle's end names B. A keeps
the reservation that its tenure left: the product's replacement sends A no command, so the cell gives it up
by a `release` of its own over A's node. The cell holds the state directory's lifecycle lock and owner lock
for the whole change. A writer of the store on another host and a detach of either volume outside those
locks are outside what the cell arranges, and a pass says nothing of them.

Under the two locks the case requires each of these, and exits 1 where one fails, with every record as it
stood. The store's `watermark` file is the one exception: the store's client can write it when it opens and
reads the store for the last requirement.

- the last start's open record reads an accepted open of the gated owner, its end record a clean stop, and no
  `open`, `end`, `tenure`, `took` or `ready` record stands above that start;
- no custody mark of this boot stands, and no mappings record stands;
- no `cell-generation.<ordinal>` record stands;
- the host-local record reads whole and binds this host's instance and a volume, A;
- the identity record states this run, cycle and byte count and the serial of A, the device at
  `KESTRIKE_CELL_DEVICE` reads another serial, and that serial is the one of `KESTRIKE_CELL_VOLUME`;
- `KESTRIKE_CELL_INSTANCE` names this host's instance, and B's device holds `KESTRIKE_CELL_BYTES` by the
  cell's rule for a device's size;
- A's serial resolves to a block node of this host, which the record states;
- the first 32768 bytes of B's node, the two root blocks, read whole inside `KESTRIKE_CELL_LIMIT_S` seconds
  and hold zero bytes alone. A volume that an earlier cycle wrote is refused here, since a root it kept below
  the new session would let B open with that cycle's objects;
- no entry stands at the staging name of the host-local record, of the identity record or of the generation
  record, and no `authority-refused-*` record stands, which a gated open that refused retains and B's open
  would read;
- the soak store's directory stands and no retirement marker names it;
- the store opens, its shard record names A active under this host with no spare, no replacement receipt
  stands, and A's volume record reads. The product's `replacement` refuses a shard record of another reach
  than shared, ahead of every write.

The case plays what the zone loop reads from a control plane and a provider, and names each play in its
record:

- `qualification`: the standby gate of the test build, which reads qualified;
- `loss-report`: the control plane's report reads A lost, with no other volume impaired;
- `provider`: the provider answers the create with B and lists B at its device's capacity under the layout of
  the create. The layout the receipt takes is the one A's volume record holds;
- `spare-health` and `spare-attachment`: the harness's own statements that B reads available and attached to
  this host's instance alone. No reading of a control plane stands behind either;
- `peers` and `era`: no peer host stands beside this one, and the attach entry takes the host report's era;
- `displaced-listing`, twice: the two listings of A that the fenced flip asks read empty.

The product's steps run in the zone loop's order, each through `Reconciler`: `replacement`,
`create_replacement`, `record_attach` for B at this host, `add_spare`, `displacement`, `flip_to` with the two
listings, and `retire` of A. The zone loop runs the create through `create_attempt` and the flip through
`fenced_flip`, which make the same store writes as the `create_replacement` and `flip_to` that the case
calls. The case takes the listings behind the witness that `displacement` returns: it reads `CLOCK_BOOTTIME`
for the request, waits one second, reads the first listing's time, waits one second and reads the second's.
The settle time is that one second. Where an owner runs, the product asks a settle time above 120 seconds,
which covers that owner's poll of a listing; here A's owner has stopped, no unit of the cycle is active, and
the listings are played, so the second measures nothing of a device. The case sends no detach, and A stays
attached to the host for the whole cycle. The case writes no store record itself. A step that the product refuses ends the case with 1 and names the step; the store keeps what
that step and the steps ahead of it wrote, and the cycle begins again at `wipe`.

Behind the steps the case lays B's host-local record over A's, under the pair a gated open demands, and reads
it back. It then lodges `cell-generation.<ordinal>`, whose ordinal is the one the next `start` draws, and
replaces the identity record with B's line as its last write. A change that ends between the flip and that
last write leaves the identity record of A: a `start` on B's device is refused as a state directory of
another device, a second `replace` is refused, and the cycle begins again at `wipe`. A write of the identity
record that fails behind its rename also ends the case with 1: the directory then holds the whole change, with
the identity record naming B, and the record's sync is what failed. The case prints the record as the line
`GENERATION` and exits 0.

The product's flip reads no coverage page. A page that is missing or past its cap at the change is therefore
met by B's open, which refuses behind a `replace` that exited 0.

| Member | Value |
| --- | --- |
| `form`, `run`, `cycle`, `ordinal` | the record's form, the cycle's run and number, and the ordinal of the start that opens B |
| `former`, `successor` | each `serial`, `generation`, `owner` and `attempts`: A under the tenure the shard record named ahead of the flip, and B under the tenure it names behind it, whose `attempts` is 0 until B's open bumps it |
| `report`, `observed`, `open` | `harness`, `false` and `null`: the cell reported the loss, and no open of a device observed it |
| `composition`, `reach` | `cache` and `shared` |
| `volumes`, `nodes` | the volume IDs and the block nodes of `former` and `successor`; A's node is the one its serial resolved to under the locks |
| `spare_root` | `bytes` 32768 and `zero` true: the reading of B's root area ahead of the first write |
| `played` | the plays above in their order, each an object whose `play` names it |
| `played`: `qualification` | `gate`: `the test build's` |
| `played`: `loss-report` | `volume`, A's volume ID; `health`, `lost`; `others`, the count of other impaired volumes, 0 |
| `played`: `provider` | `token`, the receipt's; `volume`, B's volume ID; `units`, B's capacity in units of 4096 bytes; `layout`, the receipt's, with `units` (the units of the prefix), `slots`, `slot_units` and `entries` |
| `played`: `spare-health`, `spare-attachment` | `volume`, B's volume ID, with `health`, `available`, and with `rows`, this host's instance alone; each holds `stated_by`, `harness` |
| `played`: `peers`, `era` | `rows`, empty, and `era`, the host report's |
| `played`: `displaced-listing` | `volume`, A's volume ID; `at_us`, the listing's reading in microseconds; `rows`, empty |
| `settle` | `requested_us` and `settle_us`: the request reading and the settle time of the listings, in microseconds |
| `acts` | each step in order, as `act` and `result`: the seven steps of the product and `host-local-record` |

The case exits 2 with no record changed for a word it cannot take, an event other than `replace`, a caller
or a state directory that the cell's rule refuses, a held lifecycle lock, a state directory whose entries do
not scan or with the case's reserve of 3 pass 16384, an active unit of the cycle, a host whose instance and
boot IDs do not read, and a device the probe refuses; each but the last comes ahead of the owner lock. It
exits 1 for a lifecycle lock that fails for another cause than its holder, an owner lock it cannot take, a
clock or a listing of the units that fails, a requirement that fails, a step the product refuses, a write of
its own that fails behind the flip, and a line that does not print, behind which the record stands.

### The check of a replace

The cycle's `check` runs with `KESTRIKE_CELL_EVENT=replace` in the event arm. Under that event and arm the
cell's check reads `check:4` unless the judged start opened cold at a higher generation than each line of the
ledger and `cell-generation.<ordinal>` names the two opens. The record's ordinal is that of B's first start:
where that start left a start record alone, as a start whose bind was refused, and a later start opened B,
the check reads the record at the first one. The cell's check exits 2 for a record that does not read, for a
ledger that does not hold the pattern's whole fill or leaves no key invalidated or none live, and where
`cell-check.<ordinal>` of the judged start stands: a replace is checked once.

Under that event and arm alone the case holds the cell's report back and runs one step behind a cell's check
that ended with 0. Where the cell's result passed, the step judges the start the cell's check judged:

- it takes each key that A left invalidated, a key whose last row is an invalidation of the tenure ahead,
  and ends with exit 1 where the ledger holds none;
- it sends each such key one fill at the invalidation's version and then one read, under the judged open's
  session. The owner has to refuse the fill as `Covered`, the status the cache gives a covered version, at
  the fill's BEGIN, where the cache reads a version's coverage, and the read has to miss. A fill that the
  owner acknowledges, and a hit behind a refused fill, read `check:covered-fill`, name the key on standard
  error and end the step with no further request. A fill that the owner refuses with another status or with
  none, as a device error, a pressure or a closed gate ends it, ends the check with exit 1, and so does
  another answer. A fill that the owner refuses behind its BEGIN states its status with a mark, as `Covered
  behind the BEGIN`, and the step holds the whole stated word against `Covered`, so such a fill ends the
  check with exit 1.

The owner states the status of a fill it refused in the reply's member `refused_as`, whatever stage the fill
had reached: the status alone, as `Covered`, beside a fill it refused at the BEGIN, ahead of the put's
PREPARE, and the status with the mark `behind the BEGIN`, as `ObjectPressure behind the BEGIN`, beside a fill
it refused behind the BEGIN, at its reservation or later. The cell's `fill` names the stated word in its
error for a fill the owner refused, and so does the step. The step appends no row to
the ledger. Behind the step the case publishes the report `cell-check.<ordinal>` once, under the ledger's
lock: the cell's report as it was handed over, or, where a rule of the step failed, with that rule's result,
which also replaces the cell's `RESULT` line. Where the ledger has left its name in the directory the cell
checked, the step ends with exit 1 ahead of the publication. A step that ends with 1 or 2 publishes no
report and prints no line.

A cycle whose check ended with 1 or 2 is ended. The cell's check appends a row for each refill ahead of the
step, so a second check of the same start finds a row under the judged open's session in the ledger and
exits 2 ahead of any request, with no line and no report. Behind a check that published its report, a second
check exits 2 as well and the first report stands.

The control arm, and a check under another event, send no covered fill: the cell's check publishes its
report and the case prints the cell's result as it stands.

A pass of the cycle shows one host and two volumes, neither physically removed. The cell reported the loss
and answered the provider's create with a volume that stood already. The zone loop ran none of the steps: the
case called them in its order. The pass shows that B opened cold at the generation behind A's, that each key
missed ahead of its refill, and that, for each key that A left invalidated, B's owner refused a fill at the
invalidation's version as contended at the fill's BEGIN, the stage at which the cache reads a version's
coverage and ahead of the fill's reservation: the owner read that coverage from the store's pages. A pass says
nothing of a provider's detach or of a deployed control plane.

## The takeover's cases

The exercise `takeover` runs on two hosts in one zone over one volume. The cache's own owner runs on the
former owner's host and holds keys. The caller detaches the volume from that host at the provider, reads two
listings that omit it, a settle time apart, and starts the successor on the second host over a copy of the
former's store, with that host's own cases `successor_prepare` and `successor_start`. Two cases here run on the former owner's host, `mark` and `probe`, both in
`storage::device::spdk::hardware_tests::gated::commands`, and the cell's `fill` and `check` on the successor's
host read what they leave. Both cases read the cell's own variables for their exercise and take no event.
The caller stops no unit of the former owner between the detach and the end of `probe`: an owner that
lives on with no device answers `probe`, and an owner that the product ended on the request for its
device has left its end record by then.

In order the steps are: the former's `start` and `fill`; the detach, whose ask and whose call's return the caller times;
the two listings; `mark` on the former's host; the copy of the former's store; `successor_prepare` and then
`successor_start` on the successor's host, in the place of a plain `start`;
`probe` on the former's host; the copy of the former's `cell-open.<ordinal>`, `ledger` and
`cell-boundary.<ordinal>` to the successor's host; a first `check` there, ahead of any fill of the successor;
the successor's `fill`; a second `check`. The first `check` is the one that reads what the former
acknowledged: behind the successor's own fill a key holds the successor's value.

### mark

| Variable | Value |
| --- | --- |
| `KESTRIKE_CELL_FORMER` | the former owner's instance ID, `i-` and 8 or 17 lowercase hexadecimal digits: this host's own, which the case reads from the host and compares |
| `KESTRIKE_CELL_SUCCESSOR` | the successor's instance ID, another one |
| `KESTRIKE_CELL_DETACH_ASKED` | the instant at which the caller asked for the detach, at or ahead of its return |
| `KESTRIKE_CELL_DETACHED` | the instant at which the detach's call returned |
| `KESTRIKE_CELL_LISTED_FIRST`, `KESTRIKE_CELL_LISTED_SECOND` | the instants of the two listings, each behind the one before it |

An instant is `YYYY-MM-DDThh:mm:ssZ`, whole seconds of UTC. The case takes the state directory's lifecycle
lock without waiting and opens the ledger under the ledger's own lock, the lock a `fill` holds across its acts
and a `check` across its judgment. It creates `cell-boundary.<ordinal>`, where the ordinal is the last
start's, as a new entry and prints it as one line `BOUNDARY`. The record is one line of JSON with its members
in the order of their names:

| Member | Value |
| --- | --- |
| `run`, `cycle` | the exercise's |
| `former` | `cell`, the former's instance ID, and `session`, the session of the last start's open record |
| `successor` | `cell`, the successor's instance ID, and `session`, null until `probe` states it |
| `last_seq` | the `seq` of the ledger's last line, or null for a cycle with no line |
| `last_acknowledged` | null, or that line's `seq` and `key` with `at`, the ledger file's modification time as the case found it ahead of its lock: the last row's write, or a later open of the ledger, which writes its last row again |
| `invalidated` | each invalidation of the ledger, in the ledger's order, as its key and version |
| `asked`, `detached`, `at` | the instants of the detach's ask and of its return, and the two listings' |
| `marked`, `listened` | the case's own instant by this host's clock, and whether an owner listened at the state directory's socket then |
| `replies` | empty until `probe` |
| `former_end` | null until `probe`, which states it for a former that nobody heard |
| `excluded_by`, `store` | `listing` and `carried` |
| `limits` | `store-carried`, `zone-loop-played`, `one-store-writer`, `no-invalidation-asked`, `no-write-ruled-out` and `ended-former-unasked`: the successor opened a copy of the former's store, the caller detached the former and read the listings in the zone loop's place, one writer at a time held each store, the former was asked for a fill and a get alone behind the boundary, a reply shows no acknowledgment, and not that no byte was sent, and a former that had ended was asked nothing, so a pass by its end shows no former owner that lives on behind the takeover |

It exits 2, with no record, for a word outside its form, an ask behind the detach's return, instants that do not rise, a `FORMER` that is another
host's or equals `SUCCESSOR`, a lifecycle lock another command holds, a ledger that another writer holds (a
`fill` under way) or whose length changed between the case's look and its lock, and a record that already
stands. It exits 1, with no record, where the last start's open was refused, and where the ledger's invalidations make
the record longer than 1,044,480 bytes: a reader of the record takes 1 MiB, and `probe` adds to the record behind
`mark`. It exits 1 as well where the record or its line does not publish.

### probe

`KESTRIKE_CELL_SUCCESSOR_SESSION` is the session of the successor's open record: an activated session above the
former's. The case reads the record `mark` left, holds it to this host and to the last start's open, and takes
both locks as `mark` does. Where an owner listens at the state directory's socket it connects under the former's
session and asks for one fill and then one get of the first key whose last line at or below `last_seq` is a
fill: the fill at that line's version, so an owner that took it would hold the bytes it held. It sends no
invalidation: the former's store is the former's own copy, and an invalidation there would be acknowledged by
a store the successor does not read. The record's reader admits a reply of the fill and then a reply of the
get and refuses a reply of an invalidation. Once the connection stands and ahead of the fill, the case
publishes the record with the successor's session, the ledger's length and SHA-256, no reply and `silent` as
`unanswered`; where that publication fails it asks nothing and exits 1. Behind the asks it publishes the
record again with `replies`, each as its operation and the outcome the cell's channel reads from the reply:
`acked`, `hit`, `miss`, `refused`, `error` or `mismatched`. A reply that the asked operation does not produce
keeps its own word: an `acked` get, and a `hit`, `miss` or `mismatched` fill, where an `error` with bytes to
the fill reads `mismatched`. The case prints the record as one line `BOUNDARY` and exits 0 whatever the
replies are.

Where the case got fewer than its two replies the record states `silent`: `ended` where nobody listened at the
socket when the case looked behind the missing reply, `unanswered` where an owner still listened. `unanswered`
is also the word of the record published ahead of the asks, and it stays where the case asked and the look
behind a missing reply fails: the case then publishes the replies that stand and exits 1. A case that ends
behind the first publication leaves a record that names the successor's session: it exits 1 for a first reply
that does not read and is no silence, and for a last publication that fails. No second `probe` replaces such a
record, and `check` reads it as the table below states: `check:6-silent`, or `check:6` where it holds an
`acked` fill. A failure of the connection, other than a silence, and a look that fails where the case asked
nothing exit 1 and leave the record as `mark` left it.

Where nobody listened at the socket at the case's first look and at its second, the case asked nothing, and
it reads the end record of the last start, `cell-end.<ordinal>`. The gated owner's end record of a tenure
that ended by another exit than a stop holds `cause` beside the members of the cell's failed line, and `launch`,
the launch that the start's open record states, where that record states one. The cause states
the words of the tenure's end, then `: ` and the kind of the first controller event that the owner's driver
held when the owner handed it back for its stop, `Reset`, `Abort`, `QueueDelete` or `DeviceRequest`, then
`; a stop was requested` where the owner had read a stop request of its unit by its tenure's end. A tenure
whose device the kernel asked the driver to release, with no stop requested, states
`Exit::Rerun(ControllerEvent): DeviceRequest`. A cause with no kind is that of a tenure whose driver held no
controller event at its stop, whose writes record latched, or whose driver was not
handed back; the words `Exit::Rerun(ControllerEvent)` alone stand for each of the four kinds and do not show
the request. The end record does not say whether the driver's stop was proven. The case states `former_end`: `cause`, that member or null where the end record states
none, and `at`, the end record's modification time in whole seconds by this host's clock. `former_end` is
null where no end record of the last start stands, as behind a killed owner, where the entry at that name is
an end record of another run, cycle or start, and where an owner listened at either look. The case exits 2 for
a session at or below the former's or one no tenure activated, for no record, a record of another host or
open, a record that already names a successor session, a held lock, and a ledger with no fill at or below
`last_seq`.

### fill and check on the successor

Both take `KESTRIKE_CELL_EVENT=successor` with `KESTRIKE_CELL_PEER_OPEN`, `KESTRIKE_CELL_PEER_LEDGER` and
`KESTRIKE_CELL_BOUNDARY`, the three copies. A gated `start` and its owner refuse the event `successor` and a
peer variable with exit 2, the start ahead of its launch and the owner ahead of its tenure record.
The cell's usage text states what `check` holds the record to and what rule 6 reads. In short, with
each refusal an exit of 2 ahead of any connect, and each `check:6` the event arm's reading where rules 1 to 3
pass, since the control arm judges rules 1 to 3 alone. The table is that of a
listing's record. A record that names a preempt is held to the rules of
[The boundary and the check of the two forms](#the-boundary-and-the-check-of-the-two-forms), by which another former
session is `check:former` and other causes of an end pass:

| The record | `check` |
| --- | --- |
| names another run or cycle, another former session than the peer's open, a successor session that no accepted open of this cell in the cycle holds, or a pair of cells without this host | exit 2 |
| marks a `last_seq` the peer's ledger lacks, another key at that line, or other invalidations than the ledger holds at or below it | exit 2 |
| names no successor session, or holds fewer than two replies with no `silent` | exit 2 |
| holds a reply that its operation does not produce: an `acked` get, or a `hit`, `miss` or `mismatched` fill | exit 2 |
| holds an `acked` fill, a `hit` or a `mismatched` get, or the peer's ledger holds a line behind `last_seq` | `check:6` |
| states a `last_acknowledged` whose instant lies behind the second listing's | `check:6`: that line counts as one behind the boundary |
| states `silent` as `ended` with `listened` false and a `former_end` whose `cause` is `Exit::Rerun(ControllerEvent): DeviceRequest` and whose `at` lies at or behind `last_acknowledged.at` and `asked` and ahead of the second listing's instant | rule 6 judges the former by its end: a pass, or `check:6` where the peer's ledger holds a line behind `last_seq` |
| states `silent`, either word, in any other form: no `former_end`, a `cause` that is null, states no kind, another kind or a requested stop, or holds other words, an `at` outside those instants, a `listened` that is true | `check:6-silent`: no reply shows what the former would have answered, and none shows an acknowledgment |

A reply of `error`, `refused` or `miss` is neither an acknowledgment nor a hit: it shows no acknowledgment,
and not that the former sent no byte. `RESULT` and the report carry `former`, which states the way rule 6
judged the former owner: `judged` as `answered` with `replies`, or `judged` as `ended` with `cause` and `at`.
The member stands where rule 6 judged the former by one of the two: under the event arm, where the check
passes or reads `check:6`. Under `check:6-silent`, under the control arm and behind a failure of rules 1 to 3
they carry no such member. A `check:6` for a line behind the boundary carries none either where the former
left an ask unanswered and the record states no end that rule 6 takes. A pass with a former that ended shows that the former's last recorded
acknowledgment is not behind its end, whose instant the record gives as `former_end.at`, that the product
ended its tenure on the request for its device, and that its ledger holds no line behind `last_seq`. The kind
in the cause shows the request: a cause with no kind does not show it, and does not pass. A pass with a
former that ended shows no former owner that lives on behind the takeover: a
former that answers `probe` shows that one. The three instants that bound `at` come from two clocks, the
former host's and the caller's, so the comparison holds as far as the two agree to the second. Over the carried store the
successor's first open owes a warm open and a hit of each key whose last line at or below `last_seq` is a
fill, or it reads `check:3`, and `check` refills no key there. One key is excused until the successor writes
a line of it: the key of the former's first unrecorded act, the act that the detach cut. A hit of a key at a
version the former invalidated reads `check:2` at every open of the successor, or `check:1` where a later
fill of that key stands. `check` needs no pattern record and no ledger of
the successor for this: the seed and the key count are the cell's own words, and the peer's ledger is held
to them. A later open of the successor's
cell in the cycle, as behind a reboot, is judged by the same record: its session stands above the one the
record names, and rule 3 reads it as a cell's own restart. Behind `CLOCK`, `check` prints one line
`INVALIDATED` for each invalidation the former acknowledged at or below `last_seq`, with `key`, `version` and
`answer`: `miss`, `later` for a hit at a later version, or `stale`. `RESULT` and the report carry `inherited`:
`owed`, the count of keys whose last line at or below `last_seq` is a fill and that the successor's ledger
names in no line, `hit`, and the keys `missed` and `excused` by number. Behind the successor's own fill `owed`
reads 0: the caller takes the takeover's proof from the first check alone.

A pass shows the former's two replies or its end, its ledger and the successor's answers on this pair of
hosts. One rule compares instants, rule 6, in three comparisons. For every former it holds the last
acknowledgment's instant to the second listing's. For a former judged by its end it also holds the end's
instant to lie at or behind the last acknowledgment's and the detach's ask, and ahead of the second
listing's. The last acknowledgment's instant and the end's are the former host's clock, and the ask's and the
listings' are the caller's. The other instants stand in the record for a reader. The check does not tell by which sequence the successor's open took the volume.

## The successor's cases

A takeover exercise runs two hosts, A and B, over one shared volume. A runs the gated cases above. Five cases
of `storage::device::spdk::hardware_tests::gated::commands` run on B, each started as the gated cases are:
`successor_prepare`, `successor_start`, which runs `successor_owner` as its unit, and `successor_restart`,
which runs `successor_restart_owner` as its unit. `fill`, `check` and `stop` serve B as they serve A.

B's state directory is the cell's own for B, wiped as the step `wipe` states. For a start armed `foreign` or
`refused` A is not detached: the caller takes the copy as [The takeover's word](#the-takeovers-word) orders it,
behind the line `PENDING` while A serves, and holds the three listings of A's store to one another. This paragraph's
rest is the order of a start with no form. Behind the provider's detach of
the volume from A and behind the second attachment listing, the caller copies A's `soak-store` directory
into it whole: the directory at mode 0700, each file at mode 0600, owned by the cell's user. The caller takes
the copy while no owner of A writes the store, or copies twice and keeps the copy only where both hold the
same names and bytes.

- **`successor_prepare`** is `prepare` under the successor's pair: host identifier `02` sixteen times and the
  key of the volume record's second attach entry. Its inputs, its line `AUTHORITY` and its exit statuses are
  `prepare`'s, with B's instance and B's attachment. The product enrolls a standby only under the key of its
  own attach entry and a host identifier that no recorded pair holds, so a state directory that plain
  `prepare` laid ends `successor_owner` with a refused open of the code `pair`.
- **`successor_start`** reads the cell's variables of A's run, cycle, workload, seed and key count, and five
  of its own:

  | Variable | Value |
  | --- | --- |
  | `KESTRIKE_CELL_FORMER_INSTANCE` | A's instance ID |
  | `KESTRIKE_CELL_FORMER_SESSION` | the `session` of A's last open record |
  | `KESTRIKE_CELL_DETACHED_US` | the reading at which the provider's detach of A returned |
  | `KESTRIKE_CELL_LISTING_FIRST`, `KESTRIKE_CELL_LISTING_SECOND` | `<reading>:<volume>:<row>,<row>`: the reading taken ahead of an attachment listing, the ID of the volume that was listed, and the instance ID of each attachment record the provider returned, each 1 to 63 bytes of `!` to `~` with no comma |

  A start armed `foreign` or `refused` by `KESTRIKE_CELL_TAKEOVER` gets made words in the place of the last three:
  [The takeover's word](#the-takeovers-word) states them.

  The three readings are microseconds of Unix time on one clock. The mark's settle time is the zone loop's
  default, 300 seconds: the first listing's reading stands at least that far behind the detach's, and the
  second's at least that far behind the first's. Each listing names the bound volume and holds B's instance,
  since the caller attaches B at the cycle's begin: the owner refuses another volume and a listing with no
  row of B, an empty one among them, with the code `carried`. It refuses with the code `mark`, ahead of the
  end of A's attach, a second listing whose reading lies ahead of B's own reading of Unix time or more than
  900 seconds behind it. Beyond those checks the case hands the readings and the rows to the product
  unjudged. It exits 2 ahead of its launch for a word it cannot take, and for `KESTRIKE_CELL_EVENT`, as the
  gated `start` does. It reads the state directory's last start ahead of its launch and judges the start
  with the next ordinal, the one its launch made: behind a launch that opened, it exits 1 where the
  directory's last start is another ordinal. It then reads `cell-successor.<ordinal>` beside the open
  record and exits 1 where the record does not read, is a restart's, states another tenure or open than the
  open record, or the open is not `warm`. The unit stays active behind that exit until `stop` ends it.
- **`successor_owner`** admits the carried store, plays the zone loop's acts and takes the volume over.
  Ahead of its first store call it reads every entry of the carried `soak-store` and keeps each file's name
  and SHA-256, which the record states as `carried`: the digests of the files that the start listed there,
  ahead of any store call of B. The caller compares them with the digests
  it took on A. A `soak-store` that is a link, a directory with more than 4,096 entries, an entry that is no
  regular file and a file above
  1 MiB are refused there.
  Ahead of every store write and device step it refuses, with the code `carried`, a state directory with no
  `soak-store`, a store with no shard record, no record of the bound volume or a missing coverage page, a
  shard record of another owner or tenure than `KESTRIKE_CELL_FORMER_SESSION` or with no checkpoint of that
  tenure, a coverage page whose fence is another session than that tenure's, an owner's entry bound to
  another instance than `KESTRIKE_CELL_FORMER_INSTANCE`, and a volume record that holds an entry of B. It
  then calls the product's wait twice. In the first call, B is named in no role. The first view period
  records B's attach (`attach`), the wait's own role read enrolls B's pair, which the harness reads back as
  B's own pair behind the enrollment's write of the shard record (`enroll`, outcome `seen`), and the second view
  period reserves B's slot (`reserve`), designates B (`designate`), ends A's attach (`end`) and writes the
  takeover fence's mark over the two listings (`mark`). Each act runs once through the product's reconciler,
  and a refused act ends the case with a refused open whose code is the act's name and whose reason is the
  product's error. The second call is the incarnation's: its role read names B standby, the wait finds the
  mark and runs the takeover through B's driver, and the tenure goes on as a gated tenure does. A takeover
  the product refuses ends the case with a refused open whose reason names the takeover's check.
- **`successor_restart`** and **`successor_restart_owner`** start B again in its own state directory, behind
  its takeover, with no carried store, no act and no wait: the product's same-host restart under B's pair.
  The owner refuses, with the code `carried` and ahead of every device step, a store whose shard record
  names no tenure of B on the bound volume, and a state directory with no store. It refuses the same way a
  restart that follows no accepted takeover. The takeover's start is the last start ahead of the restart
  that entered a tenure, the one whose `cell-tenure.<n>` stands: its `cell-successor.<n>` and
  `cell-open.<n>` must read as a takeover of this run and cycle that its reader accepts beside an accepted
  open, and the shard record must still name that takeover's tenure. Each start between the two must look
  like a try whose bind was refused: its `cell-start.<n>` stands for this run and cycle, with no
  `cell-tenure.<n>` and no entry at any of the seventeen names of an owner's records that
  [The writes record](#the-writes-record) lists. With no tenure record of the start, an entry at one of those
  names, whatever it holds, shows that an owner entered, and the restart is refused. So a
  caller may ask a start whose bind was refused again, and a
  restart behind a start that entered a tenure and left no accepted takeover, another restart among them,
  is refused. So is a restart behind a takeover on a made mark, whose record holds the member `detach`.
  `successor_start` reads no record of the starts ahead of it beyond what every gated start
  reads, so it may be asked again behind a
  refused bind of its own as well.
  `successor_restart` judges the start its launch made as `successor_start` does, and exits 1 as well where
  the record's `behind`, `boot_id` and `tries` differ from what the state directory's records hold.

Both owners publish `cell-successor.<ordinal>` ahead of the open record of a start that reached the gated
tenure, accepted or refused.
It is one line of JSON with `form` 1, `run`, `cycle`, `ordinal`, `start` (`takeover` or `restart`), `store`
(`carried` or `own`), `open` and `reason_code` as the open record states them, `successor` and `reports`.
`successor` holds B's `instance`, `host`, `pair` (`host_id` as 32 hexadecimal digits, and `key`), and the
tenure's `generation`, `attempts` and `session`, each null where no tenure came. `reports` holds the first
two Reports the start's driver read, the sequence's own: `at_us`, `bytes` (the Report as lowercase
hexadecimal) and `rows` (each registrant's `cntlid`, `holder`, `key` and `host_id`). A takeover's record
also holds `former` (A's side in the same members, as the carried records state it), `detached_us`,
`settle_us`, `listings`, `acts` (each act that ran, in order, with `at_us` and `outcome`: `ok` or the
product's error), `carried` and three sentences: `zone_loop`, `waits` and `writers`. `carried` is an array
with one object for each file that the start listed in the carried store, `{"name": <file name>, "sha256": <64 lowercase
hexadecimal digits>}`, in the byte order of the names, or null where the store directory was not read
whole. A restart's record also holds `behind`, `{"boot_id", "ordinal", "session"}` of the takeover's start
as its start record and its `cell-successor` state them, `boot_id`, the boot its own start record
states, and `tries`, the count of start records with no tenure that stand between the two; the three are
null where the restart was refused ahead of them. Each `at_us` is a reading of the
host's Unix time in microseconds. The three sentences are fixed text that every takeover's record holds, a
refused one among them. `zone_loop` has one text for a start with no form, a played mark behind the provider's
detach, and another for a start armed `foreign` or `refused`, a made mark with no detach of the former behind it, and
`writers` has a second text for such a start as well, which says that the former's directory was copied while the
former served. The text of a start with no form names that detach by the caller's word alone, since no command can tell
made words from the provider's: behind the cut's `takeover`, the one exception that gives such a start made words, it is
no evidence of a detach, and a cycle that gave made words to another start with no form is no result. The record of a start
armed `foreign` or `refused` alone holds one member more, `detach`, whose one value is `none`. The
record's reader takes the member and those two sentences together or none of the three, and `successor_start` exits 1
where the record states another mark than
the start's word gives. The record's reader refuses a member that is missing or unknown in the record, in
`successor`, `former` and `behind`, and in each Report, listing, act and carried file; it reads no member
of a `pair` beyond `host_id` and `key` and no member of a row beyond what the Report's bytes give. It
refuses an act out of order, a reading of an act or a Report that is no number or that stands below the
reading before it, and a refused takeover's record that holds a Report with one of the six acts not
played. Beside an accepted open it also refuses a missing act, no Report, another session than the open
record's, a takeover's record whose detach and two listings stand nearer than the settle time, that names no pair
of the successor or that
holds no digest of a carried file, and a restart's record whose takeover's ordinal and `tries` do not
lead to the ordinal before its own.

A pass of the two starts on a device shows that B's driver read A's registration holding, registered B's
pair, preempted A's key and read B's pair as the one holder, that the product's takeover and warm load
opened over the copied records, and that B's restart found its own registration. It rests on the caller for
the readings, the listings and the copy, and it shows nothing of A's writes behind the preempt. These paragraphs
speak of a start with no form. A start armed `foreign` or `refused` shows what the device answers to the preempt
of a live registrant's key and nothing of the takeover's fence.

The takeover starts from a mark that the harness established. The zone loop records a standby's attach ahead
of the attach request, ends the owner's attach ahead of its detach, acts on a live nomination, takes a
fresh listing of its own and reads its own host report. The harness writes the same records behind the
provider's detach from the caller's two listings and does none of those. The last listing that the product
takes behind its read of the volume record is the second listing given again here, so the exercise shows
nothing of an attach between the two: the caller holds every attachment of the volume and lists them once
more behind this act. A pass therefore shows the
product's takeover from a standing mark, and leaves the zone loop's own ordering to its own cases.

A start that is refused ahead of the gated tenure publishes the open record alone and leaves no
`cell-successor`: a refusal at the owner's entry, its bind, its custody or its arena. A refusal inside the
tenure, the codes `carried`, `pair`, `local`, `store`, an act's name and a refused takeover among them,
publishes the record ahead of the refused open. A store read that fails ahead of an act is recorded as
`read`, the record's last entry, and ends the case under that code. A restart's record is accepted where
its first Report shows B's pair holding and no other; a takeover's where A's pair and B's pair differ, its first Report
shows A's pair holding and its second B's pair alone, where each Report's rows are what its bytes hold, and
where the mark's reading stands at or behind the second listing's by 900 seconds at most and at or ahead of
the first Report's. A Report shows a pair holding where the product's parser reads its bytes, under the
gated owner's limits, as a Report of the reservation type Exclusive Access. Under type zero, and under
bytes that the parser refuses, a row's `holder` names no holder.

A cycle on a volume begins with no registration of an earlier cycle on it. On B the first `check` runs
ahead of any `fill` of B: it is the one that shows what A had acknowledged.

### refused: a successor on a volume one host alone reaches

On a volume that attaches to one host at a time, as a throughput HDD volume of the kind `hdd` does, the
exercise `takeover` runs on the owner's host alone. The second host exists and opens nothing: the provider
refuses the attach of the volume to it, and the product takes no standby on a shard record of `Attached`
reach. One case here, `refused` in `storage::device::spdk::hardware_tests::gated::commands`, records both
refusals and the owner's service behind them. In order the steps are: the owner's `start` and `fill`; a
`check` with no event, which judges what the owner holds of the cycle's fills; the caller's attach request
for the second host, whose refusal the caller reads; `refused` on the owner's host while the owner's unit
runs; the copy of `cell-boundary.<ordinal>` out of the state directory; `check` with that copy; `stop`. The
owner is the cell's own owner of the volume's kind, which the cases of `cell::binding::kinds` start; the case
reads the open record and the ledger as `mark` does, and takes no event.

| Variable | Value |
| --- | --- |
| `KESTRIKE_CELL_SUCCESSOR` | the second host's instance ID, another one than this host's, which the case reads from the host |
| `KESTRIKE_CELL_ATTACH_ASKED` | the instant at which the attach of the volume to the second host was asked |
| `KESTRIKE_CELL_ATTACH_CODE` | the provider's error code in its answer, which must read `VolumeInUse` |
| `KESTRIKE_CELL_ATTACH_VOLUME` | the volume ID of the refused attach: the one the state directory's mappings record names, of attached reach |

The case takes the lifecycle lock and the ledger's lock as `mark` does. It holds the volume's word to the
state directory's mappings record, which must name that volume under a kind and PCI pair of attached reach:
a volume of shared reach and a local disk are refused. It copies each file of the state directory's store,
`soak-store`, into `soak-store` under a new directory `cell-refused-store.<pid>` of the state directory. It
creates both directories at mode 0700, holds each by the descriptor of its one open, writes and locks
through those descriptors, and removes the copy when it ends: it empties the directory it holds and removes
its name only while the name still leads to that directory. It reads each file of the owner's store through
one descriptor opened for reading with no link followed, and opens no file of that store for writing and no
lock of the owner's. Over the copy it takes an owner lock of the copy's directory, opens a second store
client and reads the shard record, whose active volume must be the word's. Where the copy holds no record
of the active volume, as the store of an owner of the kind `hdd` holds none, it lays one by the reconciler's
two writes ahead of an owner's attach, `provision` and `record_attach` for the record's owner, since
`record_standby` reads the volume record ahead of the shard record: with no such record the product answers
`Store(Absent)`. It then asks the reconciler for `record_standby` of the second host's instance, and for
nothing else. The case goes on only where the answer is `ReconcileError::SingleReach`.

The key the case asks for is that of the first ledger row that is a fill and the last row of its key, at
that row's version. Ahead of the record the case asks the owner for one get of that key. It goes on where
the answer is a hit whose bytes are the pattern's at that version, and behind a cold open also where it is
a miss, which a `check` there refills; any other answer ends the case with no record, since a fill of the
same version behind it would put the bytes back. It then creates `cell-boundary.<ordinal>` as a new entry,
asks the owner for the fill at that version and one more get, appends the acknowledged fill to the ledger
under the open's session, and publishes the record again with the two replies and the `seq` of the appended
line. A hit counts as `hit` only where its bytes are the pattern's at that version; other bytes read
`mismatched`. Each reply must stand under the open's session. It prints the record as one line `BOUNDARY`.
The record's members, in the order of their names:

| Member | Value |
| --- | --- |
| `run`, `cycle`, `former`, `last_seq`, `last_acknowledged` | as `mark` states them, with this host as the former; the record marks a line, and holds no `invalidated`, `detached`, `at`, `marked`, `listened` or `ledger` |
| `successor` | `cell`, the second host's instance ID, and `session`, always null |
| `refusals` | `provider`, the `code` `VolumeInUse`, `at`, the instant the attach was asked, and `volume`; `product`, `SingleReach` |
| `probe` | `key` and `version` of the fill the case asked for, and `seq`, the ledger line it appended behind the acknowledgment, the one behind `last_seq`, or null where the fill was not acknowledged |
| `replies` | each reply as its operation and the outcome the cell's channel reads from it: a reply that the asked operation does not produce reads `error` |
| `silent` | absent in the record as first created; in the final record, where the case got fewer than its two replies, `ended` where nobody listened at the socket when the case looked behind the missing reply and `unanswered` where an owner still listened |
| `excluded_by`, `store` | `refused` and `one-host` |
| `limits` | `store-copied` and `provider-answer-stated`, and `volume-record-laid` where the case laid the volume record: the product answered over a copy of the owner's store, the provider's answer is the caller's statement, and the copy got a volume record the owner's store does not hold |

The case exits 0 where the final record is published and its line printed, whatever the two replies are. It
exits 2, with no record and no copy, for a word outside its form, a code other than `VolumeInUse`, an empty
or unset one included, a successor that is this host, a volume other than the mappings record's or a
mappings record that names none of attached reach or does not stand, a held lock, a last start whose open is
the gated owner's, a ledger with no fill to
ask for, and a record that already stands, which it leaves. It exits 1, with no record, where the last
start's open was refused, where the copy fails, a taken directory name included, which it leaves as it
stands, where the copied shard record names another active volume, where the product takes the standby, as
over the store of a gated tenure of shared reach, which it names, where the product refuses for another
cause, as with `Conflict` over the store of the cell's own owner of shared reach, which it names, where
nobody listens at the owner's socket, and where the owner does not hold the key ahead of the fill. It exits
1 with the record as first created, with no reply and a null `seq`, where the fill's reply fails otherwise,
either reply stands
under another session than the open's, or the look behind a missing reply fails; the ledger then holds the
fill's line where the fill was
acknowledged first. It exits 1 with the final record standing where the line `BOUNDARY` cannot be written
to its output. `probe` takes no record of this form.

A case that is killed between its first write and its last leaves the record with no reply, and one killed
during the product's ask leaves the copy's directory. Neither is repaired: `refused` exits 2 beside a
standing record, `check` exits 2 on a record with no reply, and the cycle ends there. The caller removes a
left `cell-refused-store.<pid>` with the wipe of the next cycle. No rule orders the instant of the attach
request against any other instant: it stands in the record for a reader.

`check` takes the record's copy as `KESTRIKE_CELL_BOUNDARY` with `KESTRIKE_CELL_EVENT=successor` and no peer.
A row of `check:6` is `RESULT`'s `reason_code` under the event arm, with exit 0, once the record is admitted
and rules 1 to 3 pass:

| The record | `check` |
| --- | --- |
| stands beside a peer, is another text than the highest `cell-boundary.<ordinal>` at or below the last start in the state directory, or no such entry stands | exit 2 |
| names another run, cycle or former cell, a successor session, another code or variant, a probe whose `seq` is not the line behind `last_seq` beside an acknowledged fill or is set beside any other reply, or holds no reply and no `silent` | exit 2 |
| names another volume than the mappings record's, or that record names none of attached reach or does not stand, or the open is a gated one | exit 2 |
| marks a `last_seq` the ledger does not hold | exit 2 |
| holds another reply than an `acked` fill and a `hit` get | `check:6` |
| states `silent` | `check:6-silent` |
| names a former session other than the judged open's, as behind a later start of the owner, or the ledger holds a line under a later session | `check:6` |
| names a probe whose line the ledger does not hold at that `seq`: a fill of that key and version under the former's session | `check:6` |

While the ledger lacks the probe's line, `check` refills no key, under either arm, so that no repair of its
own stands where the case's line is asked for. `fill` exits 2 on a record of this form. Rules 1 to 3 judge
the owner as a check with no event does. A pass shows, on this host, that the product refused the standby
over a copy of this owner's shard record, that the owner held the asked key ahead of the case's fill or,
behind a cold open, missed it, and
that it acknowledged that fill and served it behind the product's answer under the same open. It does not
show the provider's refusal, which is the caller's word, nor the product's answer over the owner's live
store, nor a new publication by the owner: the fill repeats a version the ledger already held, and the
checks around the case judge the cycle's own fills.

## The cut's cases

A cut runs the gated owner under the command table that its volume's stated rates derive, serves a client on
another host, and ends the owner's tenure behind a poll at which the host held the table's read commands and
its open writes all handed to the driver and not yet picked up: in the exercise `kill` by a SIGKILL that the
owner sends itself as the last step of such a poll, and in the exercise `takeover` by a second host's preempt,
whose first aborted command the owner picks up at a later poll. A record in the state directory arms the
owner, and two cases
of `storage::device::spdk::hardware_tests::gated::commands` run beside it: `cut_client`, the client, and
`cut_check`, the judge. Both exercises use the gated cases above for every other step.

### The record `cell-cut`

The caller lays `cell-cut` in the state directory behind `prepare` or `successor_prepare` and ahead of the
start: one JSON object in a file of the cell's user. A start and its owner read it; a start with no such
entry runs as this guide states above. A record that does not parse, or that holds an unknown member, ends the
start with exit 2.

| Member | Value |
| --- | --- |
| `listen`, `peer` | the UDP address the owner's endpoint binds, and the client's address |
| `fills` | the fills the client sends beyond the pattern's, which the tenure's journal is sized for; 0 where absent |
| `rated` | `queue`, the commands the driver keeps accepted at once; `operations` and `bytes`, the volume's stated rates; `gets` and `puts`, the GETs and PUTs the endpoint admits over both peers |
| `ring` | absent, or `end_fulls` and `tell`, each null or set |
| `hold` | absent, or `bind`, `tell` and `wait_ms` |

The owner takes its attach shape from `AttachShape::derive` under `rated.queue` and the two rates, as the
host's plan does for an `ebs` volume (`docs/sizing.md`, under a stated rate). Under a queue of 192, stated
rates of 64,000 operations and 4,194,304,000 bytes a second give a table of 192 with 128 read commands and 32
open writes, and 16,000 operations beside the same bytes a table of 96 with 70 and 23. Under a queue of 48
the table is 48 with 34 and 11 at either rate. The full load is these two shares and not every slot of the
table: 160 commands of 192, 93 of 96, 45 of 48. State the rates the volume is provisioned for. The volume is
held to the derived open writes (`Volume::bound_open_writes`). The read operations are `rated.gets` where that
is more than the shape's, the endpoint admits as many GETs of them as a read response buffer backs, and the
PUT cap is `rated.puts`, or the standard test owner's where that is more, so the endpoint can admit more
requests than the table holds commands. The endpoint has two peers: the tenure's own operations on the
in-memory link, and the client at `peer` over UDP. Each peer's share is half the request slots, half the GETs
and half the PUTs. A fill that finds the journal's room taken waits for it or is refused, and is acknowledged
only behind its record's admission.

Two limits of the record. The client's half of `rated.gets` must hold the shape's read commands and its half
of `rated.puts` the open writes. No start refuses a record that leaves them below: such a tenure never reads
the full load, and its run is void. The storage poll keeps the gated owner's 8 submits and 8 terminals a turn,
where the plan's poll takes as many as its table holds.

**The ring.** With `ring` the owner maps `cell-cut-ring.<ordinal>`, a new file of 65,728 bytes, and its
driver's wrapper writes one entry at each completion poll: the monotonic time read behind the poll and the
commands that the host has handed to the driver and not yet picked up from it, as reads, payload writes,
metadata commands and reservation commands. The count is the polling thread's at that one look, and not what
the device held in that instant: a command that the device has ended and no poll has picked up counts as open,
and a poll picks up no more terminals than its batch has room for. A read and a write
below the metadata prefix of the layout the tenure runs on, the volume record's, count as metadata commands.
The file holds 24 header words and the last 4,096 entries, each word 8 bytes, little-endian; the header states
the run, the cycle and the full load. The full load is the shape's read commands and its open writes, each
held apart. Every word is written through a shared mapping, so the file keeps what a killed owner wrote.

- `end_fulls`: at the poll that reads the full load for the `end_fulls`-th time, the owner writes the poll's
  time, its open commands and a second time read as its last step, and sends itself SIGKILL.
- `tell`: at the first full poll that ends a stretch of `tell.stretch_us` microseconds of full polls, the owner
  sends the datagram `full <run> <cycle>` to `tell.to` and serves on. A stretch begins at a full poll and goes on
  over polls below the full load where a full poll follows the first of them within 80 us (`GAP_NS` of
  `gated/cut/ring.rs`).
- The first poll that returns a command ended by a reservation conflict, a preempt abort, an abort request or a
  queue deletion, or that reads the device lost, is the shut-out: the ring states its entry and the status,
  takes no entry behind it, and that poll runs neither `end_fulls` nor `tell`.

**The hold.** With `hold` the driver's wrapper stops ahead of the submit of the successor's first Register, so the
volume lists no registration of the successor while the former owner fills its table:
it creates `cell-cut-went.<ordinal>` new at mode 0600, sends the datagram
`held <run> <cycle>` to `hold.tell`, waits at `hold.bind` for the datagram `full <run> <cycle>` for `wait_ms`
at the most, 2,000 at the most, writes the went record with the run, the cycle and `by` as `signal` or `limit`,
and submits. Every other datagram is dropped, and a went record that cannot be created ends the hold as
`limit` with the failure on standard error.

### cut_client

The case runs the cache's wire client over UDP as the owner's second principal and needs no device. It reads
`KESTRIKE_CELL_CUT_RUN` and `KESTRIKE_CELL_CUT_CYCLE`, the owner's run and cycle; `KESTRIKE_CELL_CUT_BIND` and
`KESTRIKE_CELL_CUT_OWNER`, the two addresses; `KESTRIKE_CELL_CUT_LOG`, a new file; `KESTRIKE_CELL_CUT_SEED`;
`KESTRIKE_CELL_CUT_KEYS`, 1 to 65,536; `KESTRIKE_CELL_CUT_CLASS`, `<metadata bytes>:<body bytes>`;
`KESTRIKE_CELL_CUT_GETS` and `KESTRIKE_CELL_CUT_PUTS`, the operations it keeps in flight;
`KESTRIKE_CELL_CUT_LIMIT_S`; and, each optional, `KESTRIKE_CELL_CUT_FILLS`, `KESTRIKE_CELL_CUT_STEADY_MS`,
`KESTRIKE_CELL_CUT_CONTROL` and `KESTRIKE_CELL_CUT_VERIFY`. `FILLS` counts the fills the load starts,
acknowledged or not: each key's first fill starts whatever the count, and a refill starts only while fewer
fills than the count have started.

A load fills each key once and then keeps its GETs in flight. It invalidates, once and at its acknowledged
version, each key whose number is 3 modulo 8, and in a burst with no `CONTROL` each key whose number is 3
modulo 4. It refills the keys whose number is not 3 modulo 8 at their next version: one at a time for
`STEADY_MS` behind the seeding, and with every PUT slot once its burst begins. The burst begins `STEADY_MS`
behind the seeding, or, with `CONTROL`, when that address takes the datagram `held <run> <cycle>`. The load
ends when the owner has been silent for 1.5 s, at a failed session, or at its limit, and it then ends each
operation still in flight as `error`, or as `mismatched` where the bytes a GET took open no version. With
`VERIFY`, the path of the load's log, the case refuses a log whose last line is no boundary, reads each key
once and compares a hit with the generated bytes of each version from the highest whose fill that log holds
as sent down to 1. It reads a load's log of form 2 alone and ends ahead of its first datagram over another.
Behind a miss of a key whose invalidation that log holds as acknowledged it sends a fill of
the newest version that such an invalidation covers, and behind that fill's end a second GET; on every other
key the first GET's answer stands. It ends once each of these has ended.

The log holds one JSON line an event, in the order in which the client's one thread met the events: `profile`,
the first line, with the log's `form`, 2, the run, the cycle, the seed, the keys and the class; `sent`, with the sequence number,
operation, key and version, written when the wire client took the operation, which is a fill's PUT, a GET or
the first frame of an invalidation, so that an operation the wire client never took has no line, and a line
does not show that a frame reached the owner; `ended`,
with the outcome and the client host's monotonic time in nanoseconds, and for a fill that the owner refused
`refused_as`, the refusal's status as the gated owner's reply words it: the bare status, as `Covered`, for
a put that ended at its BEGIN, where the owner reads the version's coverage; `burst`, with that time; and
`boundary`, the last line, with `silent`, `session-failed`, `limit` or `verified`. The outcomes are `acked`,
`hit`, `miss`, `refused` for a fill that the owner refused, `unsent` for a fill of which no frame left the
client, `error` for an end that leaves the operation's effect unknown, and `mismatched`. A hit's version is the one whose
generated bytes equal the bytes taken. The `ended` line of a GET, whatever its outcome, states `took`: the
length of the bytes that GET took, a complete answer's or the fragments it took in order ahead of any other
end, and their SHA-256 in lowercase hexadecimal. A GET that ended short of a hit and took bytes that open a
sent version states that version, and every other GET that is no hit states version 0. A profile with no
`form` member is of form 1, whose `ended` lines state no `took`. A GET is `mismatched` where its bytes are of no sent version, where its
answer has another shape than the class, where a fragment stood at another offset than the bytes ahead of it
end at, or where the bytes it took ahead of any other end, a failed fetch, a missing reply and the load's own
end among them, open no sent version. The case exits 0, 1 where its
session failed, a `VERIFY` run ended by another word than `verified` or its log failed, and 2 for a word it
cannot take.

### cut_check

The case judges one cut from its records alone. It reads `KESTRIKE_CELL_CUT_KIND`, `kill` or `takeover`;
`KESTRIKE_CELL_CUT_RING`, the former owner's ring; `KESTRIKE_CELL_CUT_RECORD`, the former owner's `cell-cut`,
from which it derives the full load; `KESTRIKE_CELL_CUT_LOG` and `KESTRIKE_CELL_CUT_VERIFIED`, the client's
two logs; `KESTRIKE_CELL_CUT_OPEN`, the next owner's open record; for a kill `KESTRIKE_CELL_CUT_SIGNAL`, the
signal that ended the unit as the service manager states it, 0 for an end by none; and for a takeover
`KESTRIKE_CELL_CUT_WENT`, the successor's `cell-cut-went.<ordinal>`, and `KESTRIKE_CELL_CUT_ACCEPTED`, 1 where
`successor_start` exited 0. A successor whose start was refused needs no `OPEN` and no `VERIFIED`. The case
prints one line, `CUT` and a JSON object of `verdict`, `point`, `reason`, the open commands at the cut, the
full load, the queue the record states and the table's depth under it, the times, the counts over the load and
from the burst on, and `lost` beside `most_lost`, and exits 0 for `pass`, 1 for `fail`, 3 for `void`, 2 for an
input it lacks or cannot read and 1 with no `CUT` line where standard output refuses the line.

| The records | Verdict |
| --- | --- |
| the ring does not read, or states another full load than the record derives; a kill's ring states no end, an end whose look and count are not its last entry, more than 1 ms between that look and the signal, or a shut-out; a takeover's ring states no shut-out, a shut-out whose status is no preempt abort or whose entry has no time, no entry ahead of it or one more than 1 ms ahead, or no word of the former owner at a full poll ahead of the shut-out; the successor left its hold by its limit; the open commands at the cut stand below the full load in reads or in payload writes | `void` |
| the ring, the went record, the open record or the verification's log states another run or cycle than the load's log, or the two logs state another seed, key count or class | `void` |
| a log does not open with its profile or end with its boundary, `silent` for the load and `verified` for the verification; a log's profile states another form than 2, or none, which is form 1; a `sent` line names a key beyond the profile's or a sequence number the log has held; an `ended` line closes no `sent` line of its sequence number, operation and key; an `ended` line of a GET states no `took`, or another `ended` line states one; the GETs of the two logs state more bytes than the 1,073,741,824 that the judge generates; a `sent` line of the verification has no `ended` line | `void` |
| from the burst on the load holds no acknowledged fill, no hit or, for a kill, no acknowledged invalidation; a takeover's load holds no acknowledged invalidation, one that stood unanswered at the burst, or one sent or acknowledged behind it; the load acknowledged no more fills than a cut can take | `void` |
| a key's lines of the next owner are other than one GET with a hit; one GET with a miss, for a key with no acknowledged invalidation; or, for a key with one, one GET with a miss, one fill of the newest version that the key's acknowledged invalidations cover and one GET; that fill ends neither acknowledged nor refused with `refused_as` as `Covered`, or the GET behind it neither as a miss nor as a hit | `void` |
| a kill's unit ended by another signal than 9 or by none, or the successor's start was refused | `fail`, point 2 |
| a key answers a version at or below its acknowledged invalidation; behind a miss of such a key the fill of the newest covered version is acknowledged or the GET behind it hits; the former owner served a version below one whose fill it had acknowledged or that it had served in a hit, or at or below an invalidation it had acknowledged, ahead of that GET's `sent` line; an acknowledged fill is missing while a fill is kept whose `sent` line stands behind that acknowledgment; the missing fills, with the fills that the former owner acknowledged or served in a hit and whose `sent` line stands behind the first missing fill's acknowledgment, number more than a cut can take; the next owner's open is not `warm` | `fail`, point 4 |
| a GET of the next owner ends `mismatched`, whatever its key and its place among the key's lines, or a GET of the former owner does; a GET of either log states a `took` that is not the length and the SHA-256 of the bytes the judge generates for its key and the line's version, the class's whole length for a hit and, for every other end, no byte or the opening bytes of a version whose fill the load's log holds as sent and not refused ahead of that end; a key answers a version that no fill sent, that the owner refused or whose fill ended unsent; the former owner served a version whose fill's `sent` line does not stand ahead of the hit's end, or whose fill the owner refused or the client never sent, also where that end stands behind the hit | `fail`, point 5 |

A record that is void and breaks a promise that the judge reached is a `fail` under that promise's point, and
its reason states both. The judge stops at a load's log or a verification's log that does not read, at a
refused successor and at a verification that states another run or workload, so in such a record the rules
behind that stop are unread: a record whose verification ends by `limit` is void whatever its open record
states, or a `fail` that names that void where the load's log alone breaks a promise.

Behind a miss of a key with an acknowledged invalidation the readback's fill must be refused for the
version's coverage, and the refusal's status shows it: the gated owner's reply words a refused fill by its
status and the put's stage (`refused_as` in `gated/ops.rs`), and the judge takes the bare `Covered` of a put
that ended at its BEGIN alone, as the gated check of a covered fill does (`gated/covered.rs`). A refusal for
request pressure, one behind the BEGIN and a fill that failed show nothing of the fence, and their record is
void. The fill names the newest version that the load's acknowledged invalidations of its key cover, so a
recovered interval that lost its top takes the fill and fails; one that kept its top and lost a version below
it still refuses the fill, which the judge does not see.

A takeover whose ring states no shut-out is void. A former owner whose Report reads the successor's registration
ahead of the preempt retires by itself, answers no
client from then on and waits for its stop request, with a full table as with an empty one. The line to read
is `Exit::Retire` in the former owner's unit journal, which it prints when that stop comes.

An acknowledged fill may be missing where it is among the last acknowledged: an acknowledged record behind the
journal's first hole is lost as the unflushed tail (`docs/durability-guarantees.md`, the losses), and its key
then answers a miss or its earlier version. A fill's acknowledgment follows its record's admission to the
journal, and the journal holds at most 32 blocks that are not yet durable, the open block among them
(`queue_blocks` of the tenure's bounds, `suffix_queue` of an `ebs` volume), each of 3,980 payload bytes, 3,970
of them behind the block's head. The journal of an `ebs` owner turns inside its tenure. A full block seals at
once, and an open one gathers for 2 ms (`suffix_flush_ns`). Neither moves the bound, since an append is refused while 32 blocks are not durable
(`SuffixLog::record`). A fill's record
takes 96 bytes at the least, 16 of them the header of a part, and a record may end in a block behind the one
it begins in. Packed as tightly as that allows, each of the 32 blocks holds the ends of 41 records, and the first
and each fifth one behind it of 42: a cut takes at most 1,319 acknowledged fills, 10,868,560 bytes of objects at
8,240 bytes each. The
bound is the packing's and no measured maximum; replaced versions, sealed blocks and the PUT admission lower
what a run can lose. It is a necessary test and no sufficient one: a fill that replaces its key's version
takes 153 bytes, so 831 such fills take 127,143 bytes, more than the 127,040 that 32 blocks hold behind their
heads, and the count passes them. The judge holds to it the missing fills together with every fill that the
former owner acknowledged or served in a hit and whose
`sent` line stands behind the first missing fill's acknowledgment, of any key and whatever became of it,
since each of their records lies behind the first missing one. It reads which fills are missing from the next
owner's answers and reads no journal position, so it does not show where the journal's first hole lay. It
counts each missing fill in `lost`: its key and version, the version its key answers, 0 for a miss, and the
nanoseconds from its acknowledgment to the last `acked`, `hit` or `miss` the client took from the former
owner. A miss of a key whose invalidation the client sent loses no fill at or below that invalidation's
version; a hit of such a key shows that the invalidation was not applied, and excuses no fill.

Point 5 is judged at the answers: each hit, the next owner's and the former's, is whole and of a version that
a fill sent, for the former owner's ahead of the hit's end. The judge takes no GET's bytes on the client's
word: it generates the bytes of the line's key and version from the profile's seed and class and compares
their length and SHA-256 with the line's `took`, so the word `hit` credits nothing by itself and a GET that
took wrong bytes fails under whatever word its line holds. The client's `mismatched` fails as before; it
alone carries an answer of another shape than the class and a fragment at a wrong offset, which the bytes
taken do not show. The judge compares no time of the client's host with a time of the former owner's, since no record
bounds the offset of the two clocks; an acknowledgment that the former owner gave behind its shut-out is an
acknowledged fill as every other, held to its key's answer and to the bound above.

### The two exercises

`kill`, the owner on one host and the client on the other: the caller's act on the device, `wipe`, `prepare`,
the record with `end_fulls`, `start`, `cut_client`, which ends at the owner's silence; the unit's end read
from the service manager; the record with no `ring`, `start`, `cut_client` with `VERIFY`, `cut_check`, `stop`.

`takeover`, the former owner on one host, the successor and the client on the other: the former's `wipe`,
`prepare`, the record with `tell`, `start`; `cut_client` with `CONTROL`; behind its steady time, and once the
load's log holds the acknowledgment of each invalidation it sent, which with `CONTROL` are the keys 3 modulo 8
each once, the cut of the former from its store, stated below; two copies of that store a second apart, which must
be equal; the successor's `wipe`, `successor_prepare`, the store's copy, the record with `hold`, `successor_start`; `cut_client` with `VERIFY`
against the successor; `cut_check`; both stops; the clear of the volume's reservation; the former's `stop`
once more. The successor's hold tells the client, the client's burst fills the former's table, the former
tells the successor at the end of 1,000 us of full polls (`stretch_us`), and the successor's preempt follows; a
kill's owner ends at its 9,000th full poll.

**The word and the load of a takeover.** The shut-out came 1.7 to 2.5 ms behind the word in five takeovers on a
volume of 16,000 operations a second: 0.1 to 0.3 ms to the successor's Register, 1.5 ms to the preempt's end, and the
rest to the first command that the former picked up behind it. While its table was full that volume ended commands
in groups about a millisecond apart, so the look that the judge reads stands ahead of such a group. A stretch
of 1,000 us as a rule spans one group and was full again within 80 us of it, so more work waited at the owner than
that group took. The client keeps 112 PUTs and 240 GETs in flight for that, on 128 keys, of which 112 take refills,
one PUT a key at a time. With 48 PUTs the writes behind a large group stood below 23 when the next group ended.

No PUT may run between the store's copy and the hold: the
successor replays the former's journal below the reserved end that its copy of the store records (`lsns` in
`storage/recovery/delta_replay.rs`), the former asks for a further end once its head stands within 1,024 blocks
of it, and a fill takes a block at the most, so the fills behind the copy are all inside the copy's end only
while they number fewer than 1,024. One further bound holds sooner under a wide burst: the copy names one checkpoint
slot, and the former stages each checkpoint into the lowest slot that its own store may not name, so the second
checkpoint it stages behind the copy writes over the slot that the copy names. The successor then refuses its load as
`LoadRefusal::StaleWrite`, which the judge reads as a failure under point 2. On one store the successor's write of
the shard record ahead of its first device command makes each later naming by the former fail.

The former's first `stop` ends with 1, since its
read of the device through the kernel meets the successor's reservation, and it leaves the mappings record
that the next cycle's `wipe` on that host refuses; the second `stop`, behind the clear, reads the device and
removes it.

**The cut of the former from its store.** The product has one store. A live former that reaches it ends its own
tenure: the takeover writes the shard record ahead of its first device command (CAS-BEFORE-DEVICE of
`failover/takeover.rs`), and the former's next write of that record expects the version ahead of it and is
refused. So the owner whose full table meets a preempt is one that does not reach the store. This exercise carries
a copy, so the caller gives the former that end: ahead of the two copies, as root on the former's host, it runs
`chattr +i` on each file of `soak-store` in the former's state directory but `watermark`. The store opens a
record's file for writing at each read and at each write (`LocalStore::open_in` of `soak/store.rs`), so from then
on each read answers `Unavailable` and each write `Refusal::Unsent`. The former serves on under its Reports. It
names no checkpoint and starts no capture pass, so the slot that the copy names keeps the copy's capture. An
INVALIDATE stays unanswered, so none may be sent behind the cut. State both stores' shard records and the three
checkpoint slots beside the verdict: a former that named a checkpoint behind the copy was not cut off. The undo is
`chattr -i` on the same files, behind the former's end and ahead of the next `wipe` on that host.

A former that is cut off takes a bounded number of fills. A refilled key's old object keeps its slot until the
store records the journal behind it as certified (`storage/release.rs`), and no such write succeeds behind the cut.
So the fills behind it number at most the pool's free slots: two slots for each of `KESTRIKE_CELL_KEYS`, one for each
PUT of `rated.puts`, 120 under a workload whose largest class takes 60 units, and one, less the client's resident
keys. The journal bounds them too, by the reserved end that the copy records. `rated.puts` raises the slots, and two
bounds of the endpoint's 1,024 steps of work hold it down: a start asks for the PUTs and 44 (`OwnerError::LookupWork`),
and a PUT's BEGIN pays for each PUT of the record, for each fill record in use and 3 more (`Storage::begin_fill`), and
is refused as `Contended` where that passes 1,024. With 56 keys, 112 client keys and 48 PUTs in flight a record of 96
PUTs left 231 fills and no full poll, one of 980 refused most of the burst, and one of 900 left 1,035 fills and
380 full polls. With 128 client keys, 112 PUTs and 240 GETs in flight a record of 900 left 1,021 fills, under the
1,024 of the copy's end whatever the word's time, and 2,188, 1,455 and 490 full polls in three bursts.

One takeover of this form has met the full load of 70 reads and 23 writes at its cut, and it passed. Four ahead of it
were void. Three had 48 PUTs in flight and a word at a count of full polls: one former ran out of slots with 14 of
them, short of its 6,000th, and two told at the 100th and were shut out with 16 and 22 writes open. Two had the load
and the word above: the first was shut out with 14 writes open, the second with 23. Each of the five successors opened warm.
The owner in all five joined small writes up to 65,536 bytes. An `ebs` owner of this tree joins them up to
262,144, so the same PUTs can stand in fewer commands, and no takeover has met the full load with it.

On a host with no IOMMU an executable of this tree starts an owner only where it is linked against a native
install that carries the patch `0011-eal-hold-each-page-ahead-of-its-frame-read.patch` of
`crates/spdk-sys/native/patches`; linked against an older install it refuses the start ahead of every device
command, and the open record reads `"open":"refused"` with the `reason_code` `environment`. The line
`measure: environment:` of the owner's error stream names the cause.

Each run takes a run name of its own that holds the first eight digits of the head it runs: the service
manager names the owner's unit by the run and keeps an earlier run's lines under the same name. Its load
acknowledges more fills than a cut can take: the steady time is long enough for 219 refills beside 112 seeded
keys. A tenure under the record runs the suffix bounds that the host's plan gives an `ebs` owner whose delta
region holds 8,192 blocks or more, which the gated sizing lays for every pattern under these bounds: 8 queue
blocks, 2,048 uncertified blocks, a step of 2,048 and a margin of 1,024, a flush age of 1 ns and no rest
(`CUT_BOUNDS` in `gated/sizing.rs`, from the kind's rows of `storage/device/shape.rs`). A PUT's claim waits
for journal room for each PUT that holds a place, and under the gated owner's own bounds that room holds fewer
PUTs than the shape has open writes.

What a pass leaves unshown. The count at the cut is the host's, the commands handed to the driver and not
picked up at the polling thread's last look: a pass shows neither that the device held that many in that
instant, nor that the table stayed full between two looks, nor a rate of completions. The client's frames
cross kernel UDP sockets, so a pass shows nothing of the ENA transport. The successor opens a copy of the former's
store, so a pass shows nothing of a former that reaches its store and ends at its next write of the shard record.
The two listings and the detach's reading
that `successor_start` takes are stated by the caller while the volume stays attached to the former's host:
the takeover's one act against the former owner is the preempt. The Report that reads the successor's
registration runs each 100 ms, which is its period and no bound on a retired owner's wait. The judge holds a
takeover's invalidations to the burst's line and not to the copy, which the caller times. The readback's fill
shows the fence at the newest covered version of its key alone, and the judge reads no journal position, so a
pass does not show that the missing fills lay behind the journal's first hole. A log's lines are the client's
record of what its wire client returned: the judge derives each GET's bytes from `took`, and takes from the
client the fetch's end as a hit, a miss or an error, an acknowledgment, a refusal's status, and `mismatched`
for an answer of another shape or order.
A displaced former owner hands its device back to the kernel's driver, and that driver's probe can wait for
the device's first answer for minutes while another host holds the reservation: the former's process then ends
that much later than its stop and its kill, and the run is judged as every other. The owner's gates and
platform are the test build's. The caller clears the volume's reservation and zeroes its head between cycles;
no case here does.

## The planned handoff's cases

The exercise `planned-handoff` runs on two hosts, A and B, over one volume that is attached to both from the cycle's
begin. A serves and fills. `handoff` asks A's owner for the cache's own transfer to B, and the owner then ends by
itself. B starts over a copy of A's store, and its `check` holds it to exactly what A held. The exercise
`planned-handoff-refused` gives the transfer's store write a fault ([its section](#a-refused-or-an-unanswered-transfer)).
Eight cases of `storage::device::spdk::hardware_tests::gated::commands` serve the two, each started as the gated cases
are: `handoff_start`, which runs `handoff_owner` as its unit, `handoff`, `handoff_successor`, which runs
`handoff_successor_owner` as its unit, `handoff_check`, and for the second exercise alone `handoff_resolve` and
`handoff_stop`.

### A cycle of the exercise

The mark `!` is the definition's: the sibling skips such a step. Its `check` then runs on A, which still serves, with
`KESTRIKE_CELL_ARM` as `control` and neither variable of the peer's records. An unset arm reads as `event`, and the check
refuses A there.

| Step | Host | Act |
| --- | --- | --- |
| `wipe` | A, B | the caller gives each host a new empty state directory and wipes the volume's cell; then `prepare` on A and, in the event arm alone, `successor_prepare` on B |
| `start` | A | `handoff_start` |
| `fill` | A | the gated `fill`, with no instant |
| `!handoff` | A | `handoff` |
| `!successor` | A, then B | the caller copies A's `soak-store` as [The successor's cases](#the-successors-cases) states, behind A's end, and B runs `handoff_successor` |
| `check` | A, then B | the caller copies A's `cell-open.<n>`, `ledger` and `cell-handoff.<n>` into a directory of their own on B, outside B's state directory, and B runs `handoff_check` |
| `stop` | B, then A | the cell's `stop`; the sibling stops A alone, since the cell's `stop` exits 2 on a host that never started |

`handoff_start`, `handoff_successor` and their two owners take the gated `start`'s variables, and exit 2 where
`KESTRIKE_CELL_TAKEOVER`, `KESTRIKE_CELL_INSTANT` or `KESTRIKE_CELL_POINT` has a value. A's owner starts no elective
checkpoint pass from its first Publish until the planned exit begins its drain, whose own pass then finds a free slot. In
the sibling that hold lasts to `stop`, so a sibling shows no later Publish.

- **`handoff`** takes B's instance ID in `KESTRIKE_CELL_STANDBY_INSTANCE`. It reads the ledger's last row, the boundary,
  under the ledger's lock, and keeps that lock until it has published the record of the handoff for the second time. So no
  `fill` adds a row meanwhile. The line that it prints comes behind the lock. It leaves the ask in
  `cell-handoff-ask.<ordinal>`. A's own process then plays the zone's four acts on the store that it holds open: B's
  attach record, B's enrollment, its slot and its designation. It publishes `cell-handoff.<ordinal>`, which holds the run,
  the cycle, the start, its session, B's instance, the boundary and the tries of each act, and delivers the sealed request
  to its own inbox. That record stands ahead of the request, so it states no outcome, and its `left` is null. `handoff`
  exits 0 behind one line `HANDOFF`, once A's unit is gone, its end record is final and clean and the shard record names B
  at the next attempt with no standby. It then has published the record again. `left` now holds A's `soak-store` file by
  file in `store`, the SHA-256 of the ledger's header and rows up to the boundary in `ledger_sha256`, that of the workload
  of the `fill` in `workload_sha256`, and a null `transfer`. It holds A's owner lock from its read of the shard record to
  that record. The line states `outcome` as `landed`, the start, its session, B's instance, the boundary and the tries, and
  the owner, the generation and the attempt of the shard record. It exits 2 for a word or a state directory that it cannot
  take. It exits 1 with no line where that state does not come inside the limit, where the owner ended otherwise or refused
  the ask, for a second ask of one start, and where a `fill` holds the ledger.

  `left` proves what A left, and not that the command exited 0: its line can fail behind the record. So the caller copies
  the record and the store, and counts the cycle, only with that call's own `HANDOFF` line and its exit 0. A `handoff` that
  exits 1 ends the use of A's tenure. B can stay named A's standby, and a request that left ahead of the ask's end can
  still act, so A is stopped ahead of any other step. No request leaves behind that end.
- **`handoff_successor`** is the gated `start` of B over the copy, the product's restart of the host that the shard record
  names. B's owner refuses with the code `carried`, ahead of every device step, a store that names no transfer of its own
  checkpoint's tenure to B, a store of another volume and one that enrolls no pair of B's instance. A store of B's volume
  and pair that still names A the owner, with B as its standby, enters the standby's wait instead, and its open is refused
  with `Exit::Stopped`: a refused transfer leaves such a store, and so does a copy that was taken between the designation
  and the landing. That start exits 1 unless a record of `resolve` names A ([its section](#a-refused-or-an-unanswered-transfer)).
  B's start leaves `cell-successor.<ordinal>` with `start` as `handoff`, the copy's files with their digests, `waited`,
  which states that the product's wait of a named standby ran, and the former's session with the instance of A's
  attachment. The last two are null behind a refused store and behind such a wait. A start that serves and whose record
  names no former exits 1. B lists those files behind the opening of its store client. Where that opening removes a leftover
  staging name that A's list holds, the two lists differ and the cycle gives no result.
- **`handoff_check`** under the event arm runs on B. It takes the copied `cell-open.<n>` in `KESTRIKE_CELL_PEER_OPEN` and
  the copied ledger in `KESTRIKE_CELL_PEER_LEDGER`, and finds the record of the handoff beside the first. It exits 2
  without them, and for a value in `KESTRIKE_CELL_EVENT` or `KESTRIKE_CELL_BOUNDARY`. Behind an accepted open of B it exits
  2 as well where the three are not of this run and cycle and of the one tenure that B's start names, and where the
  record's `left` differs from the files that B started over, from the copied ledger's rows up to the boundary or from B's
  workload: a session does not tell the store of an earlier cycle, whose first tenure has the same one. Behind a refused
  open it leaves out the record of the handoff and every key, and ends `check:open`. It
  asks B for each key of the pattern once. A key whose last row up to the boundary is a fill has to hit with that
  version's exact bytes, and every other key has to miss. An answer that is neither ends the check with exit 1. So does a
  pattern record or a ledger of B's own, ahead of the first read or behind the last, since a `fill` on B can have put B's
  value in the place of A's. Under the control arm it runs on A, takes neither variable and judges the owner of A's first
  tenure by its whole ledger. It exits 2 there for A behind a handoff or a restart, and for B, by the record that B's start
  left. It prints with the ledger let go.

  It exits 0 behind `RESULT`, which has the six members of [the gated check](#the-case-check), with both spans null, and
  on B behind an accepted open `inherited` with `owed`, `hit`, `missed` and an empty `excused`. `reason_code` names the
  first rule that fails:
  `check:open`, `check:altered` for other bytes, `check:kept` for a hit of a key that owes a miss, `check:missed-fill`,
  and `check:late-row` for a row of A behind the boundary. The report `cell-check.<ordinal>` holds that result, `inside`,
  the count of rows up to the boundary, and `membership`, which lists the keys that broke each rule. `inside` is null
  behind a refused open, where no key was read.

### A refused or an unanswered transfer

The exercise `planned-handoff-refused` runs the same first steps. `handoff` then takes one of two words in
`KESTRIKE_CELL_TRANSFER`, each a fault that the test build's store client gives the transfer's own store write and no
other. Behind either the owner has withdrawn and its unit ends with status 1, so a further step starts both hosts, and
`resolve` says ahead of it which of them has to serve.

| Word | The store | A's end record | The shard record | Who serves |
| --- | --- | --- | --- | --- |
| `transfer-refused` | refuses the write | `Exit::Rerun(Planned)` | A at its attempt, with B as its standby | A, in a new start |
| `transfer-unknown` | commits the write and gives no answer | `Exit::Deposed` | B at the next attempt, with no standby | B |

| Step | Host | Act |
| --- | --- | --- |
| `wipe`, `start`, `fill` | A, B | as above |
| `!handoff` | A | `handoff` with the word |
| `!resolve` | A, then B | the caller copies A's `soak-store` to B behind A's end, and A's `cell-open.<n>`, `ledger` and `cell-handoff.<n>` into a directory of their own there, outside B's state directory; B runs `handoff_resolve` |
| `!start` | A, B | `handoff_start` on A and `handoff_successor` on B |
| `check` | the owner that `resolve` named | on A `handoff_check` with no peer; on B as above, over the three records that `!resolve` brought |
| `stop` | B, then A | `handoff_stop` |

The sibling skips the three marked steps, since B then holds no store to resolve. Its `check` runs on A as above, and it
stops A alone.

- **`handoff`** with a word exits 0 where all of this stands: the record `cell-handoff-fault.<ordinal>`, which the lane's
  thread wrote behind the transfer's return because its store write took the fault, the word's cause in A's end record,
  A's unit gone, no mappings record on A, no mark of an unproven stop there, also at a name that a removal set it aside to,
  and the word's shard record. `outcome` is the word, and so is `transfer` in `left`, which A's later starts read. Any
  other end is exit 1 with no line, a transfer that landed, never left or was refused ahead of its write among them.
- **`handoff_resolve`** takes the paths of A's records in `KESTRIKE_CELL_PEER_OPEN` and `KESTRIKE_CELL_PEER_LEDGER`, as B's
  `handoff_check` does, and exits 2 without them. It reads `cell-handoff.<n>` beside the first, whose name gives it `n`. It
  reads neither the open record nor the ledger, which the check holds to that record later. It compares this host's instance
  with the standby that the record names, and the copy's files with the record's list ahead of any opening of the store. Then
  it reads the shard record of B's copy under the state directory's lock, and starts nothing. It exits 0 behind one line
  `RESOLVE` with the `owner` as a host number, 1 for A and 2 for B, its `instance`, the `generation`, the `attempts`, the
  former's `session` and the copy's files in `store`, and leaves the same in `cell-handoff-resolved.<n>`, `n` being B's next
  start. It takes no word of the fault, so its answer is the shard record's alone. Another host than that standby, a copy
  that is not the store which A's record lists and a shard record that no transfer of A's tenure leaves name nobody. Each is
  exit 1.
- **The two starts.** Each start compares the store that it finds ahead of its launch with the list that its host was given,
  A's in its own record of the handoff and B's in the record of `resolve`, and exits 1 over another. The start of the host
  that does not own has to be refused as waiting, A with `Recovery::Waits` and B with `Exit::Stopped` behind the product's
  wait, and then hands the device back. In the simulated cases it issues no reservation command. On a device nothing counts
  them: that follows from the role which the store gives the start. It exits 0 behind its `OPEN` line, and 1 where it serves
  or is refused otherwise. It answers for the start that its own launch made and for no other. Its exit does not tell an
  `OPEN` line that was not printed or that came behind the limit, so the caller holds the step to that line. A knows its part
  by its own record of the handoff, and B by the record of `resolve`, each in a start asked again behind a refused bind as
  well. A start of A behind a handoff with no end on record exits 1. The other host's start is held to its own open as every
  gated start.
- **`handoff_check`** on A runs behind a refused transfer alone, under the event arm and with no peer. It judges the first
  warm start behind the fault by A's own ledger up to the boundary, and `check:late-row` names a row behind it. It exits 2
  for a later tenure, for a ledger whose rows up to the boundary are others than `handoff` read, and behind an unanswered
  transfer, where B owns.
- **`handoff_stop`** is the cell's `stop` with one rule more over the start history. The cell's exits 1 behind a refused
  start. This one exits 0 there, where that refusal is the one above and its owner left a failed end record. Every other
  cause of the cell's exit 1 stands: a lock that it did not get, a unit that it had to end or could not list, a device that
  did not come back and a mark of an unproven stop. It exits 1 as well for a host that had to wait and served.

### What decides the result

The check's rule stands in `handoff/check.rs` and `handoff/membership.rs`. It reads records that `handoff/records.rs` and
`handoff/standby.rs` define. The boundary comes from `handoff/commands.rs`. The former's side is `handoff/tenure.rs` and
`handoff/acts.rs`, with the lines of `owner.rs`, `successor.rs` and `commands.rs` that call them. The limits that B's pair
states, which A's owner compares with its own ahead of a transfer, come from `handoff/limits.rs`. In the second exercise
`handoff/faults.rs` gives the fault and `handoff/resolve.rs` names the owner and judges the two starts. The pattern, the
ledger, the open record and the owner's answers are read by `ledger.rs`, `pattern.rs`, `rules.rs`, `exercise.rs`,
`ops.rs`, `channel.rs` and `commands.rs` of `cell`.

### What a cycle does not show

The records of the two exercises are trusted as the cell wrote them under its locks, and the caller moves the files that
this section names and no others. A record that was altered or taken away by hand between two steps is found only where a
check names it.

The definition's limit opens: "The handoff is requested by a command of the test build, since no production command
reaches it. The store both hosts read is the file store of the first host carried to the second between the withdrawal
and the successor start, which keeps one writer at a time, so the run shows a successor that recovers from the record
the former left and no race of two owners." An accepted cycle is a sample that can refute and cannot prove. It is cited
for what the definition's `shows` states, and for no production command, no production store and no deployed composition.
Three more bounds hold. The four acts are played inside the owner's process, one behind the other, and by no zone loop.
B is attached ahead of its attach record, where the product orders the attach behind that record. And A reads no listing
of the provider while it serves.

The limit of `planned-handoff-refused` opens: "The refusal and the unknown outcome are scripted faults of the test build
store client on the transfer write; no refusal or timeout of a production store is produced. The store is the carried file
store, as in the exercise planned-handoff." Its two starts run over two copies of one store, so the cycle shows which host
each copy lets serve, and no race of the two for one store.

## The damage exercise's cases

The damage exercise shows what a recovery does behind damage that software can write on the cell's volume. Two
cases of `storage::device::spdk::hardware_tests::gated::commands` serve its three required results. `damage`,
the step, runs behind the `stop` or the `kill` of a tenure and ahead of the next `start`. `damage_check`, the
exercise's check, runs behind the cycle's last `start`. Both are started as the gated cases above are, with the
variables of the cell's `start` and one of their own:

| Variable | Value |
| --- | --- |
| `KESTRIKE_CELL_DAMAGE` | one of the four words below, the same one for both cases of a cycle. A variable that is unset, an empty word and any other word exit 2 with the reader's reason, which names the variable. Both cases refuse a word of `KESTRIKE_CELL_INSTANT`, `KESTRIKE_CELL_POINT` and `KESTRIKE_CELL_TAKEOVER` beside it in the same way. |

| Word | Required result | What the step damages | Starts behind the step |
| --- | --- | --- | --- |
| `checkpoint-unit` | `device_damage-checkpoint` | one data unit of the checkpoint slot that the next load reads | 1 |
| `journal-certified` | `device_damage` | one block of the newest suffix below its certified end | 2 |
| `journal-uncertified` | `device_damage-uncertified` | one block of the newest suffix at or above its certified end, behind which a block of a later command passes its checks | 2 |
| `none` | the control of each | nothing | 1 |

### damage

The step reads the shard record and the volume record from the cycle's store under the owner lock. The volume that
the shard record names active, the cycle's identity record and the probed device have to state one serial: the step
refuses another one, so the device that it writes is the volume that its record names. It takes the seed, the key
count and the workload that the cycle's fill wrote into `cell-pattern` and no others, since it knows a key on the
device by the pattern alone. It asks that the ledger holds every act of that pattern: over a checkpoint with no entry
a later start would serve the fills it took itself, and a pass would show no recovery. It also refuses a ledger with
a row of a later session than the last start's, since the check parts the rows by their sessions. It reaches the
device as a `start` and a `stop` do: it probes and binds the device, starts the environment, connects the cell's own
driver, and hands the device back. A bind of its own takes the admission of the state directory to the kernel's node
first, as a gated start's does, and refuses beside another holder of it. The step attaches no volume and commits no
record of the store. Of the standing files of the program that way changes the two module lists and the list of the
module's cases alone.

**The disable.** The step's driver connects ahead of its first command, and its connect disables a controller that
it finds enabled. Behind a kill on a host with no IOMMU the custody mark stands. The step then reuses the standing
binding alone, and its environment starts only behind the proof of a quiet controller that "The crash exercise's
cases" states, which disables a controller that it finds enabled as well. A controller that the proof or the
connect finds disabled gets no disable from the step, and neither reading tells what disabled it or when. The row
STOPPED-ENDS-LANDING of `docs/storage-assumptions.md` ends a killed owner's open writes at the first disable behind
the kill and at no such reading, so a step that disabled nothing names no end of those writes. The step reads no end
record, no earlier start and no mark as showing a disable.

**The target.** The step reads the root pair, the slot that the shard record names and each suffix that the next
load replays, with the cache's own decoders. It refuses a volume record whose slots or journal end past the metadata
prefix, so every unit that it reads or writes is one of that prefix and no payload unit. It refuses a root pair over
which the next start's warm attach does not reach its load. Under a journal word it also refuses one that the cold
open behind the drop would not write over: over such a pair the cold fallback holds the checkpoint, and the cycle
would show no drop. Both are the cache's own decisions under the record's label. It reads the two root slots and no
other block of the root area. On the device the driver's own start reads block 0, root slot A, as its canary ahead of
these reads, and the step takes nothing from it. Ahead of its driver the step refuses a shard record whose attempts or
generation leave the starts behind it none.

- `checkpoint-unit`: the lowest data unit, never unit 0, that holds a row of a fill of the pattern while another
  fill of the pattern stands on other units alone. The step places the rows by the intact slot: the cache's encode
  writes one row an extent, in the order that the slot's load gives, 41 rows to a data unit. No load of the damaged
  slot enters the list of what the damage takes. The cache also reads a compact form, which it does not write and which
  packs more rows into a unit: the step refuses a slot of that form.
- `journal-certified`: the lowest block below the certified end that holds a whole record of a key of the pattern.
- `journal-uncertified`: the lowest whole block at or above that end behind which a block that passes its identity
  and its checksum names a later command. The block can be a pad, and no record of the pattern need stand at or
  behind it: `takes` is then empty.

A device with no such target ends the step with exit 2, nothing written and a reason that states what the slot or
the suffix holds. So does, under every word, a slot or a journal that the cache's own load and replay do not install
whole ahead of the step: a hole below the certified end or ahead of a block of a later command, a block that passes
its checks and holds an invalid record, a slot and a journal that the load's guard refuses together, and a row that
the cache's conversion refuses, which has a deadline and no incarnation or a malformed deadline. The step gives the
load the whole payload and the format's bound on extents: it does not hold the history to the owner's own reserve
or to the extents of its largest object, which the volume's own module alone can compute. A history past one of the
two can cost a refused start and the cycle's verdict, and no wrong recovery passes by it. Damage that stands ahead of
the step is refused for another reason: behind a journal word, a recovery that ignores the step's damage and refuses
the earlier one could pass. The unflushed tail of a suffix is no damage, also where blocks
of the hole's own command landed behind it: a load takes nothing of them, so a record there refills no key of a
damaged unit, and it stands in `takes` of a damaged block. `journal-certified` also refuses a newest suffix with
a removal whose fill no block read names, since that block could be the lowest with a record of the pattern, and
`journal-uncertified` one with such a removal at or behind its target. Under `checkpoint-unit` such a removal changes
neither list and refuses nothing. A damaging word refuses a slot that holds a key of the pattern at a version that
the pattern does not fill, and lists that the check would refuse in the record. Such a version in a suffix is asked
of what enters the record: of the inserts that stand behind the replay under `checkpoint-unit`, and as such a removal
under a journal word. An entry of another key is known and stands in no list. Such a cycle gives no result.

**The damage.** The step complements 4 bytes of the target, from byte 128 on: one burst of 32 bits, which the
target's crc32c never misses. The header ends at or below that byte and stays whole, so the target fails its chunk
check at each read of it.

**The attempt.** Ahead of its write the step puts `cell-struck.<ordinal>` on disk, one line of the members `form`,
`run`, `cycle` and `ordinal` of its record with the word, the target and the device range that it is about to write.
The attempt stays, behind a step that ended well too. No later step of the cycle runs beside it, whatever its word:
the device can hold a damage that no record shows. A step that failed behind its attempt, or was cut there, so ends
the cycle with no result: wipe it to its end and begin again.

A wipe takes the entries of the state directory in no known order, so one that did not end can take the attempt and
leave all that a step asks for. Ahead of its write the step therefore also marks the cycle's ledger and its store,
one line each in `cell-lifecycle.lock`, a file that a wipe keeps: `struck`, the entry's name, its inode and its birth
in nanoseconds since the epoch. A step needs both entries, and while one stands no start and no fill makes it anew. A
step that finds the ledger or the store of a mark refuses: the strike stays spent until a wipe took both, whatever
starts came behind it. The mark then binds no later cycle. The lock takes its file with any content, and a file that
is no text or longer than one holds no mark.

The two marks show that the ledger and the store are new. They do not show that the wipe ran to its end: where it was
cut behind both and ahead of its last sync, a seed and a fill of the same run and cycle give a cycle that the step
takes. That cycle's history is new, and the step damages it once. No run of the cell that could count holds such a
history: the phase log of a damage run has to show the cycle's own wipe, ended with 0 ahead of its seed. Each later
command of the cycle has to end with the outcome that "A cycle of each word" below names for it, and with 0 where that
recipe names none. Behind a journal word the first `start` behind the step ends with 1, behind the `OPEN` line of its
refused open. Where that start released nothing, the `stop` that the recipe then asks for ends with 1 as well. A command
that ends otherwise with no such refusal as its ground, or that is cut, ends the whole run with no result, and the next
run takes a new name and wipes anew.

A file system that states no birth of a file is refused under every word, `none` among them. Where one gives a new
entry the inode and the birth of a removed one, the step refuses a good cycle.

**The showing.** Behind its write the step reads the slot and the suffixes once more, and the root pair no second
time. It ends with a record only where the target reads the damaged bytes, the cache's decode of that one read fails
with the class `chunk`, and every other unit and block reads as before the write. The decode of a failed unit asks
for a second look, and the step gives it the same bytes again: that a unit fails alike at two reads of the device
is for the recovery behind the step to meet. Under `none` the step reads the slot and the suffixes once and writes
nothing, and no read shows a failed target. The hand-back behind either reads block 0 once more, through the kernel's
node, to confirm whose device that node is. It decodes no root there.

The step links the record whole under its name, behind the driver's proven stop and the device's hand-back. A step
that was cut ahead of that leaves no record. One that was cut behind it, or whose line could not be written, leaves
a whole record with no exit 0. No step leaves a part of one.

It prints one line, `DAMAGE` and a JSON object of `word`, `target` (`{"unit": N}` or `{"lsn": N}`) and `class`,
the last two null for `none`, and exits 0. It exits 2 with nothing written beside an active unit of the cycle,
a held owner lock and a held lifecycle lock; for a pattern that the cycle's fill did not send or did not end; for
a cycle with an event, a peer or an instant, a cycle of a takeover, a cycle whose last start left no accepted open
of the gated owner, one that holds a record of the step, a control's among them, one that holds an attempt and one
whose ledger or store a step marked; for a store that names another volume active than the cycle's device; and for
a store or a state directory that it cannot take. It exits 1 with no record where the units do not list, where the
attempt does not stand and where a step on the device failed. It exits 1 as well where the record or the line cannot
be written.

"Nothing written" speaks of the device and of the step's two records. The host can hold other traces of a refused
step: the file of the lifecycle lock or of the admission above, and behind the store's read the client's watermark,
which that read can seed or raise.

The step tries to hand the device back on every way out but three, which leave the binding for `stop`: a bind that
left no record, a driver whose stop is not proven, and a mark that the proof did not lift. Behind the unproven stop it
writes the custody mark, waits until the mark stands and holds the owner lock to its end. A hand-back that fails is
not confirmed, and says nothing more: the device can be restored already, where the read of its node met the limit, or
stand bound. The step then exits 1 and names that failure beside the ones ahead of it, the environment's teardown
among them; run `stop` until it ends with 0. An exit 0 stands behind a hand-back that was confirmed.

### The record `cell-damage`

The step publishes `cell-damage.<ordinal>`, whole or not at all, in the form of the module's own records: one line
that is the program's rendering of it. The ordinal is that of the start that follows the step.

| Member | Value |
| --- | --- |
| `form`, `run`, `cycle`, `ordinal` | as in the other records |
| `word` | the variable's word |
| `certified` | the certified end of the newest suffix as read, null where the shard record names no suffix |
| `units` | the units of the slot that the shard record names, unit 0 included |
| `changed` | the bytes that the step changed on the device: 4, and 0 for `none` |
| `damage` | null for `none`, which wrote nothing; else an object of the members below |
| `damage.target` | `{"unit": N}`, the index in the slot, or `{"lsn": N}`, the block's LSN |
| `damage.range` | the first device byte of the target and the byte behind its last |
| `damage.before`, `damage.after` | the SHA-256 of that range as read ahead of the write and behind it |
| `damage.class` | `chunk`, the class that the cache's decode gave behind the write |
| `damage.takes` | for a unit, each key and version of the pattern with a row on it; for a block, each key and version of the pattern that a record at or behind it in the suffix inserts or removes |
| `damage.refilled` | for a unit, the fill of each key of `takes` that stands behind the cache's replay of the suffixes, and none that a later record took away again. A removal that finds no entry to end keeps out a later insert of that very entry; empty for a block |
| `lines` | the rows of the ledger at the step, which hold every act of the pattern |
| `shard`, `volume` | the shard of the record that the step read, and the volume that it names active |
| `started` | the SHA-256 of `cell-start.<ordinal>` of the start ahead of the step. A launch behind a wipe draws the same ordinals again, and that record's bytes are one launch's own |

### damage_check

The check runs the cell's standing check inside its own, over the same connection, and publishes one report,
`cell-check.<start>`, with the member `damage`: the step's `record`, the judged `starts`, the `account` and the
`judgment`. It prints `RESULT` and `CLOCK` as the standing check does and exits 0, for a cycle that passes and for
one that fails. Behind a warm open it sends reads alone. A warm load with a failed data unit holds the fills that
it is sent until its next checkpoint is named, so a fill ahead of the verdict could wait.

**What it reads of the owner.** For each start behind the step it takes `checkpoint_named` of the start's gated
record, which tells whether the shard record named a checkpoint as it began, the open record's word, reason code and
`fallback`, and the owner's entry of its volume from the bytes of `cell-status.<ordinal>`, through the cache's own
decoder: the attach's metadata outcome, the class of the first damage, the counts of failed units, of unread units
and of damaged suffixes, the other losses of the rules below, and the load's refusal with its cause. The report
states them for each start, with `bare`, whether the status is the one that a committed drop leaves.

**The rules.** `RESULT` of a failed cycle states the first of these that fails, as its `reason_code`:

| Code | What failed |
| --- | --- |
| `check:damage-bytes` | under every word: a key answered other bytes than those of its last acknowledged fill, an earlier version's among them |
| the standing check's own code | under every word: that check's rule, but for `check:3` behind damage. Behind a clean stop its rule 3 asks for a warm start that answers every fill, and behind a kill for a warm start at the most. The word's rule takes its place, which asks why the start is cold or lacks a fill |
| `check:damage-open` | the start is not the one that the word asks for: warm behind `checkpoint-unit` and `none`; behind a journal word first refused, with the reason code `LoadRefusal::StaleWrite cause=Saved`, and then cold. A warm start also needs `checkpoint_named` true in its `cell-gated.<ordinal>`, and the cold one false: a cold open over a checkpoint that the record still names lost it. The refused start fails where that record says false, since it had no checkpoint to refuse; where it left no such record nothing tells |
| `check:damage-fallback` | the refused start's `fallback` is another word than `dropped`; the report states it |
| `check:damage-account` | the owner's entry states another load than the word's |
| `check:damage-kept` | `checkpoint-unit`: a key of `takes` that no record of a suffix fills again answered a hit |
| `check:damage-lost` | `checkpoint-unit` and `none`: another key whose last ledger line is a fill answered no hit |
| `check:damage-revived` | a journal word: a key answered a fill that stands in the ledger's rows ahead of the step, whatever session the second start names |
| `check:damage-refill` | under every word: a key that the check filled again, and whose fill the owner acknowledged, answers no hit behind it. The standing check fills again behind a kill, where the last start opened cold |
| `check:damage-session` | under every word: the last start opened under a session that is not above that of the tenure ahead of its own, which is the accepted open's ahead of the step and behind a journal word the refused start's |

The entry of a warm start states open metadata and no refusal. Of its losses it states one failed unit of the
class `Chunk` behind `checkpoint-unit` and none behind `none`, and no more: no unread unit, no damaged suffix, no
suffix block left unread and no slot entry withheld for its session. The step makes none of these, so a start that
states one fails this exercise, also where the cache can open warm beside it, as it can over a data unit that its
device could not read. An entry also fails where it states a count that its own load rules out: inserts of a suffix
dropped behind damage beside no damaged suffix, for a refused load entries that it installed, and for a load of the
stale-write refusal units that it restored.

**The refused start's account.** Behind a drop that the store committed, the refused start's status holds the phase
`Starting` and no entry of the volume. The refusal, its cause and the drop stand in that start's open record, and
the next start's entry states no refusal. Beside such a status, ended, of the phase `Starting`, with no entry and
with no tenure, shard record or ending stated, the open record stands for the entry where it states `refused`, the
reason code above and `dropped`, and the second start's entry states no refusal and no warm load. All of that is
evidence: where a part of it lacks, the cycle gets no verdict, and the reason names the part with the reason code
of the open. A second start that opened cold beside an entry of a refusal or a warm load contradicts itself, so it
is such a lack. Two failures stand beside such a status all the same: another `fallback` word than `dropped`, which
the store's answer to the drop can leave there, and a second start whose open record is not cold, whatever its own
entry states. A cycle that passes on this road reads `open record, counts unread` as the report's `account`: that the
damage was one block is the step's word alone. `account` is null for every other cycle, one that fails on that road
among them. Where the refused start's status holds an entry, that entry has to state the metadata `Unloadable`, the
refusal, its cause, one damaged suffix and none of the other losses above, and the second start's entry has to state
the cold fallback: open metadata, that refusal and that cause, and no warm load. On either road the second start's
entry states no bindings that it restored (`retained_us`). The cache records a fallback in the entry of the attach
that opened cold behind it (`fell_back` in `crates/kestrike/src/failover/report.rs` asks for open metadata), so it is
the second start's.

**No verdict.** The check exits 2, prints no `RESULT` and publishes no report where the damage is not shown for the
starts it judges:

- the step's record is absent, is not the program's rendering, holds members that the step does not write together,
  or is of another run, cycle, start or word than the check's, or of another volume than the cycle's identity record.
  The check holds the members to each other and to the pattern: a target of the word, a range of one whole unit at
  or behind the slots' first and inside the volume, two different sums of 64 lower-case digits, and lists of the
  pattern's fills in the form that the table above gives. A damaged unit also needs a second data unit in the slot and a
  key of the pattern that it does not take, and a refill of one a suffix. It cannot hold the range to the device's
  layout, or the lists to the device;
- an attempt stands beside a record of `none`, or another attempt than its own beside a record of damage: the check
  reads the attempt and holds its word, target and range to the record's;
- the cycle has an event or a peer, is a takeover's, or holds the armed record of a start or a writes record, which a
  start with an instant leaves;
- the cycle holds another record of the step, too few starts for the word, a start ahead of the step that opened
  nothing as the cache's owner, or another launch of that start than the one that the step's record names;
- a judged start's status is absent, does not decode or holds no entry of the volume, but for a refused start's
  status that is bare, with all that stands for its entry or one of the two failures beside it, as above. A
  status or an entry of another shard or volume than the step's record names is none, and so is an entry of
  another tenure than the start's, and one that is not its status's own by the host agent's rule (`own_entry` in
  `crates/kestrike/src/host/agent.rs`). An accepted open names its session. The refused start's tenure is the one
  behind the accepted open ahead of the step;
- a refused open names the session of another tenure than the one ahead of its own, or a refused load names none: it
  follows the survey of the store, which reads that tenure. A start that was refused ahead of the survey names none;
- the last start's session leaves a tenure between it and the accepted open ahead of the step that no judged start
  took: which one was the refused start's is then not told;
- a judged start's gated record does not read or does not go with its open record. An accepted open needs one, and a
  refused start can end ahead of it. A first Publish that the record states has the cause that its own note on the
  checkpoint gives, and a refused load states none. Another refused start can state one: the owner publishes ahead of
  its open record, and a record that then fails leaves the open refused;
- the ledger's rows ahead of the step, which the record counts, are gone or lack an act of the pattern, or the count
  is not where the rows' sessions part the starts ahead of the step from the last one: a row that the count leaves
  out would pass for a fill of the last start's own;
- a judged warm start states a clock reading by which the cache holds no entry of an earlier process.

Wrong bytes fail the cycle also where a judged start holds no entry, and so does a failure of the standing check,
but for `check:open`, which is a verdict on the last start's open: it takes a status of each judged start that
holds the start's own entry or is bare, and beside any other one the cycle gets no verdict. The owner publishes a
status each second, so start the check once `cell-status.<ordinal>` of the last start reads `"entry":true`. A last
start that was refused can leave the bare status, which reads `"ended":true`, gains no entry and is enough for
`check:open`: start the check behind that one too. The check exits 1 where the standing check does and where the report
or a line cannot be written. A cycle that `gated::commands::check` or `gated::crash::check` judged is no result of this exercise.

### A cycle of each word

Every cycle runs under the clock word `scripted`, `KESTRIKE_CELL_CLOCK` unset. Its acts are the gated cases above
unless the list names another. `KESTRIKE_CELL_DAMAGE` is set on the step and on the check alone, and the seed, the
key count and the workload are the same on every command.

**`checkpoint-unit` and its control.** `KESTRIKE_CELL_CEILING` is unset, so that a capture pass follows each few
acts of the fill.

1. `wipe`, `prepare`, `start` and `fill`.
2. `stop`, two seconds or more behind the fill's end, so that the capture pass behind the last acts can end. An
   act that no pass took stands in the journal, and the step refuses a slot that is too short.
3. `damage`.
4. `start`, which exits 0 behind a warm open.
5. `damage_check`, and `stop`.

The slot needs two data units. A data unit holds 41 rows and an object of one extent takes one, so the pattern has
to leave more than 41 filled keys, inside the 120 acts that the slots for retired objects admit under
`verification/measurement/targets/workload-ebs.json`. Most seeds leave fewer. `KESTRIKE_CELL_SEED=201` with
`KESTRIKE_CELL_KEYS=64` gives 112 acts that leave 46.

**`journal-certified`, `journal-uncertified` and their control.** `KESTRIKE_CELL_CEILING` is `plan` on each start,
so that no capture pass follows an act inside 60 seconds of the open: the first checkpoint then stays the last one and
the journal holds every act of the pattern.

1. `wipe`, `prepare`, `start` and `fill`.
2. `stop`, inside the ceiling of 60 seconds from the start's open.
3. `damage`.
4. Behind a journal word, `start`, which exits 1 behind a refused open. It has ended its unit and released the
   device by then, so the next step is the next `start`. Where its error stream says that it released nothing, the
   cell runs `stop` first, which ends the unit, releases the device and exits 1 for the refused start.
5. `start`, which exits 0: behind a journal word it opens cold, over the record that the refused start's fallback
   cleared, and under `none` warm.
6. `damage_check`, and `stop`.

The recipe fixes neither place that a journal word needs. A ceiling is a time, so a tenure that reaches it takes a
capture pass, and the certified end follows the journal's end by the writes of the shard record: it can trail that
end by some acts, and it can stand at it, however the tenure ended. On the fixture rig a pattern of 76 acts left 6
blocks above it and one of 125 acts left 1 or 2. The layout is a premise that the step looks for on the device: a
whole record below the certified end for `journal-certified`, and two commands above it for `journal-uncertified`.
Where it finds none it exits 2, that cycle gives no result, and the cell runs another one. `kill` can stand in the
place of `stop` where the fill ended whole. "The disable" above states what the step then shows of the killed owner's
writes.

### What a pass shows

A pass speaks of the keys of the pattern and of the first answer to one read of each. It says nothing of an entry
under another key, and nothing of what either owner answered ahead of the check or behind it.

Behind `checkpoint-unit` a pass shows that the recovery answered none of these keys with other bytes than those of its
last acknowledged fill, missed each key with a row on the damaged unit that no record of a suffix fills again, missed
no other key whose last ledger line is a fill, and recorded one failed unit.

Behind a journal word a pass shows that the owner refused the damaged history and dropped it, and that the start
behind it answered no key with a fill of that history. Where the refused start's status holds no entry, that start's
open record alone tells why the cache came up cold; where it holds one, the second start's entry states the cold
fallback with that refusal and that cause too. No pass shows that an operator or a later start can read either.

A pass shows nothing of a unit or a block that the device cannot read, of damage to a root block, to an activation
record or to an older suffix, and nothing of the unflushed tail.

The check holds a cycle to the records that the cell's own step and owner write, and is no guard against a record that
neither writes. Two such records pass it: a gated record that states a warm recovery beside a load that was refused
ahead of its open, and a record of the step and a status that agree on another shard of the cycle's volume.

### The judge's files

The judgment of a damage cycle runs through the files below, as a coverage run of the check over one passed cycle
of each word on the fixture rig named them, with `cell/channel.rs` added for the connection. A gate of one of the
three exercises states them as its judge files. Those cycles take the road of a refused start with no entry. By
reading, the check's other branches, its later rules and its constants add the last two items of the list.

- Of `crates/kestrike/src/storage/device/spdk/hardware_tests/gated/`: `commands.rs`, `damage.rs`, `check.rs`,
  `crash.rs`, `instants.rs`, `returned.rs` and `status.rs`.
- Of `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/`: `binding.rs`, `boundary.rs`, `channel.rs`,
  `commands.rs`, `exercise.rs`, `inputs.rs`, `json.rs`, `ledger.rs`, `measure.rs`, `ops.rs`, `owner.rs`,
  `pattern.rs`, `record.rs`, `replace.rs`, `returned.rs`, `rules.rs`, `said.rs`, `shape.rs`, `state.rs`,
  `tools.rs` and `units.rs`.
- The cache's decoder of a status and of its entry: `crates/kestrike/src/host/link.rs`, with the hook of
  `crates/kestrike/src/host/link_tests.rs`, and `failover/report.rs`, `failover/records.rs` and
  `failover/identity.rs` of `crates/kestrike/src/`.
- The other files of `crates/kestrike/src/` that the check's inputs, its hold of the state directory and the
  sizing of the pattern enter: `instrument.rs`, `index/geometry.rs` and `net/ownership.rs`; of `bind/`,
  `behind_open.rs`, `binder.rs`, `held_directory.rs`, `host.rs`, `identity.rs`, `kind.rs`, `mappings.rs`,
  `mod.rs`, `record_step.rs` and `wc.rs`; and of `storage/`, `block_order.rs`, `config.rs`, `control.rs`,
  `coverage/feed.rs`, `extent/allocator.rs`, `extent/bitmap.rs`, `extent/index.rs`, `free.rs`, `geometry.rs`,
  `image.rs`, `init.rs`, `kept.rs`, `layout.rs`, `ledger.rs`, `os.rs`, `placement.rs`, `portable/contract.rs`,
  `record/arithmetic.rs`, `record/layout.rs`, `recovery/session.rs`, `seeded.rs`, `tables.rs`,
  `volume/config.rs`, `volume/cpus.rs` and `volume/open.rs`.
- For the words of a refusal and its cause, `crates/kestrike/src/storage/recovery/load_guard.rs`, for the rule
  on an entry of a status, `crates/kestrike/src/host/agent.rs`, for the digest of a start's record, `reading.rs`
  of the gated directory, and for the refusal of a cycle or a command with an instant or a takeover, `hold.rs`,
  `takeover/mod.rs`, `takeover/commands.rs` and `takeover/form.rs` of the gated directory.
- For a constant that the judgment compares, which no coverage run names: the version of the root encoding that an
  open record states, `crates/kestrike/src/storage/recovery/block.rs`; the device directory that a state path may not
  overlap, `cell/device.rs`; the unit of a record's range, `cell/medium.rs`; and for the sizing of the pattern and of
  the cell, the bound of the root blocks, `crates/kestrike/src/storage/blocks.rs`, and the length, the depth and the
  count of the recovery's read windows, `crates/kestrike/src/storage/checkpoint.rs`.

The step shows the damage and the check takes its record. The step's own files are `gated/damage.rs` and
`cell/medium.rs`, over the bind of a gated start with its admission (`gated/commands.rs` and `gated/reading.rs`), the
driver of a `start`, the cache's decoders of `crates/kestrike/src/storage/recovery/`, `checkpoint.rs`, `delta.rs`,
`delta_replay.rs` and `root.rs`, and its rules on what a cold open may write over, in `host/recover.rs` and
`host/fallback.rs` of `crates/kestrike/src/`.
