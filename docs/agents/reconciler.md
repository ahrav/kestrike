# Zone reconciler service

Read this before you deploy, configure or run the zone reconciler service,
or change `crates/kestrike-reconciler`. The service runs one zone's
reconciler loop. It observes and plans: it reads the store and the EC2
control plane, and in a build without the lab cfg it writes no store
record and makes no mutating provider call. A lab build whose
configuration holds `lab_acts` carries its plan out where its start's
premises hold, which they do not on this tree
([The acting start of a lab build](#the-acting-start-of-a-lab-build)).

## Commands

`format-set` takes no argument. `running-file` takes the absolute path of
each kept executable it is given. `marks` takes the absolute path of one
watermark file. Each other command
takes the absolute path of the configuration file. `check`
and `install` also take the absolute path of a candidate directory file
and, where given, of a kept copy to compare it with, and `install` takes
the candidate's digest and the absolute path of the directory lock file.
`sealed` also takes, where given, the name of one field of the zone part,
and `report` the absolute path of one host report file:

```sh
kestrike-reconciler init --config /etc/kestrike-reconciler/config.json
kestrike-reconciler run --config /etc/kestrike-reconciler/config.json
kestrike-reconciler verdict --config /etc/kestrike-reconciler/config.json
kestrike-reconciler marks /var/lib/kestrike-reconciler/watermark
kestrike-reconciler check --config /etc/kestrike-reconciler/config.json --candidate /etc/kestrike-reconciler/directory/directory.json.new
kestrike-reconciler check --config /etc/kestrike-reconciler/config.json --candidate /etc/kestrike-reconciler/directory/directory.json.new --prior /etc/kestrike-reconciler/directory/directory.json.kept.1646ccdc --prior-sha256 <the digest recorded for the kept copy>
kestrike-reconciler install --config /etc/kestrike-reconciler/config.json --candidate /etc/kestrike-reconciler/directory/directory.json.new --sha256 <the digest check printed> --lock /var/lib/kestrike-directory-lock/kestrike-directory.lock --directory /etc/kestrike-reconciler/directory/directory.json
kestrike-reconciler format-set
kestrike-reconciler sealed --config /etc/kestrike-reconciler/config.json
kestrike-reconciler sealed --config /etc/kestrike-reconciler/config.json --field zones.gate.state
kestrike-reconciler report --config /etc/kestrike-reconciler/config.json <the absolute path of a host report file>
kestrike-reconciler running-file
kestrike-reconciler running-file --kept <the absolute path of a kept executable>
```

`kestrike-reconciler --help`, or `-h`, prints the usage and this guide's
path on standard output and exits 0, or 1 where standard output refuses
the text. A word behind either, other than `--version` or `-V`, is a
refused command line: `--help --version` prints the version, since the
version word is answered ahead of the parse.

`init`, `verdict`, `check`, `install`, `sealed`, `report` and `running-file` each print a
report on standard
output. Where standard output refuses the report, as `/dev/full`, a pipe
whose reader has gone and a file at the process's file size limit do, the
command prints one line on standard error,
`kestrike-reconciler: standard output: <error>`, and exits 1 where its work
alone gives 0; a `verdict` whose read was incomplete prints the line and
keeps its 5, and a `running-file` whose digest reads `unread` prints the
line and keeps its 1. The command's work stands as it stands at exit 0. Standard
output can then hold the report's first bytes, as a file that reaches its
size limit inside the report does: use what a command printed there
behind its exit 0 alone, and what `running-file` printed there behind its
exit 1 only where every line of the word stands whole
([Commands](#commands)). The line of
`init` ends `; recorded the empty watermark in <state>`, and the line of
`install` ends `; candidate <path>: installed as directory file ...`, the
text of its second report line, with the kept copy and both digests. `run`
prints a status line each tick and no report: a status line that standard
output refuses is dropped, and the run goes on. Every command ignores
`SIGXFSZ` from its start, ahead of its first line, so a standard error at
the process's file size limit takes no line, the exit status stays what
the command's work gives, as the 2 of a refused command line or
configuration, and no command ends by that signal.

- `init` validates the configuration and every file it names, creates the
  state directory with mode 0700 when it is absent (its parent must exist),
  syncs the directory's parent, takes the directory's lock and records the
  empty store watermark. It runs once per state directory: a directory that
  already holds a watermark is refused, so a watermark the service raised is
  never reset. A directory that holds no watermark but another entry is
  refused too. The other
  entry can be a status file of an earlier run whose watermark was lost, and
  `init` cannot tell that from an entry that was there before the service,
  such as a file system root's `lost+found`. Every open of the state directory, by `init` and by `run`,
  first removes a `watermark.tmp` of the service's user that holds no bytes, or
  that holds the empty watermark beside a `watermark` that loads, is missing
  or is refused for what it is or holds. It removes one that holds marks, in either format the
  service reads, where its bytes are the
  table a whole record writes for those marks, the file a crash between the
  record writer's link and its rename leaves, or the marks of the `watermark`
  beside it in key order in that file's slot count, the file a stop inside a
  converting reload leaves. A build that writes the other format the service
  reads leaves such a file in that format, and the open removes it on the
  same conditions. Before that removal the open reads the
  `watermark`, writes its bytes back and syncs it. The open
  refuses with exit 4 and a line that names the entry and its directory
  where another `watermark.tmp` stands: one that decodes in neither format
  the service reads, one in another layout, one that holds the empty
  watermark beside a `watermark` of a version the build does not read,
  beside one whose read failed or beside one on another mount than the
  state directory, or a whole one
  that holds marks beside a `watermark` that is missing, stands on another
  mount than the state directory, fails to load, or
  fails its write-back or its sync. Both commands ignore `SIGXFSZ` before the
  open, so a write-back past the process's file size limit returns `EFBIG`
  and the open refuses with that line. Behind a kept entry the open loads the
  `watermark` once, and that one load picks the line's step. Where the load
  returns a watermark, finds no file, or refuses the file for what it is or
  holds as this build reads it, the line's act says to move no kept staging
  entry, with the service stopped and no file put in the place of
  `watermark` or under a staging name, and ends `see RB-control-plane step 3`.
  [RB-control-plane](../runbooks/failover/RB-control-plane.md) step 3 gives
  that act: it keeps the service stopped, moves nothing and escalates
  with the line, and the entry moves on the escalation's word alone. An
  earlier build's line gives an act that opens
  `with the service stopped, move each kept staging entry aside by hand` in
  that act's place, and step 3 holds over the whole of it. The
  command of the item on a kept staging entry in
  [RB-bind-volume](../runbooks/failover/RB-bind-volume.md) step 3,
  `kestrike-bind --move-kept`, takes a directory that holds a `bind.lock`,
  and the state directory holds none. A missing or damaged `watermark` is
  restored as
  [RB-store-degraded](../runbooks/failover/RB-store-degraded.md) states. A
  line whose act says
  to keep the `watermark` and each kept staging entry in place asks for no
  move either, whether or not it names a format version. Behind a move that
  the escalation rules, an `init`
  over a directory that holds no `watermark` still refuses, since the moved
  entry stands in the directory: it ends with the line of a directory that
  holds another entry, which states its own act. Each open also prints one
  line on standard error for each `watermark.tmp` it removed,
  `removed the staging entry "watermark.tmp" in <directory>: a file of user <uid> with one name, empty`,
  or with `<n> bytes that its record's proof accepts` in the place of
  `empty`; that line reports a removal and asks no act. A
  line whose cause is the mount of the `watermark` or of the kept entry
  itself gives no such step
  ([State directory](#state-directory)), and a line whose kept entry stands
  beside a `watermark` that the load finds on another mount ends with that
  placement text and gives none either. A line that names a format version
  of the `watermark` names a file whose header states a version that the
  build does not read: run the build that wrote the file
  and restore nothing ([State directory](#state-directory)). A kept
  staging entry beside such a `watermark` stays in place for that build, which
  reads the `watermark` or names its damage, and an entry that build
  keeps as well goes by that build's own line; the line names the version ahead of that
  step, also where the entry is kept for its own bytes.
  An entry at `watermark.displaced` beside such a `watermark` stays in place
  for that build as well: this build cannot show what that `watermark` holds,
  so the comparison below is made under the build that wrote it.
  Where the load fails in any other
  way, as a failed read, a file that the service's user cannot open or a
  symbolic link at the name does, the `watermark` is shown neither damaged
  nor of another version: the step says to keep the `watermark` and each kept
  staging entry in place and to restore nothing, and the line ends with the
  read's own error. Move, remove and restore nothing on that line. A run of
  another build and a move of a kept entry are each a start or a repair of
  step 3 of
  [RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service):
  take that step, behind its read of the evidence of step R1 of
  RB-store-degraded, ahead of either act, and take neither where that read
  shows a hold on the unit or cannot be made.
  A crash inside a start's reload of the `watermark`, or a file another party
  put at `watermark` while the reload ran, can leave an entry at
  `watermark.displaced`. The next start removes the entry where it is a
  watermark of the service's user with mode 0600 and one link, holds no mark
  ahead of the `watermark`'s and none that conflicts with them. Over any other
  entry there the start refuses with exit 4, once the table is open, and a
  line that names it, whichever format the `watermark` has. The line is the
  record writer's own and opens
  `the displaced name "watermark.displaced" holds an entry, and this write changed nothing`:
  its `record` is the `watermark`, and its `owner` is the process that
  writes it, here the service. The entry can be the newer of the two: a
  watermark restored
  while a start ran ends there. Where the operator's own restore put it there,
  the operator keeps the service stopped, moves `watermark` out of the
  directory and renames the entry to `watermark`. For any other entry, with the
  service stopped, the operator compares it with `watermark`, by the lines
  `marks` prints for each of the two, and moves it
  aside by hand only where `watermark` is the file the service last wrote
  and holds every mark the service raised. Where that is not shown, since a
  file another party put at `watermark` can stand there with the
  reload's file beside it, the operator keeps both files, leaves the
  service stopped and escalates.
  [RB-control-plane](../runbooks/failover/RB-control-plane.md) step 3 holds
  over both acts and over the act the line gives: it keeps the service
  stopped, moves nothing, reads the marks of both files and escalates with
  the line and the readings, and the entry moves on the escalation's word
  alone. Step W1 of
  [RB-store-degraded](../runbooks/failover/RB-store-degraded.md), under
  "A lost watermark file", applies only where it is established apart from
  this entry that the service did not last write `watermark`: that the file
  was lost or replaced.
- `run` validates the same files, takes the state directory's lock, loads
  the recorded watermark before it sends any request, opens the store
  client over it and starts a
  tick at most once per `tick_us`. Each tick
  rereads the directory file, surveys the zone with `ZoneLoop::tick`,
  replaces the status files in the state directory and then prints one
  status line on standard output ([Status output](#status-output)). Ahead
  of the status line of the first tick whose sealed status it published,
  the run prints one line `status_schema=<n>`, the schema of that status
  ([The sealed status's schema](#the-sealed-statuss-schema)).
  SIGTERM or SIGINT ends the run after the tick in progress with exit 0; a
  stop that arrives before a tick starts ends the run before that tick. A
  tick after which the store client reads withdrawn ends it with exit 3. A
  directory file that fails a check during a run, or names another zone,
  leaves that tick's shards `Unobserved` and names the failed check on
  standard error, behind the tick's number and ahead of the tick's status
  line, as
  ``tick 7: directory file <path>: missing field `format` at line 1 column 2``.
  A file that the tick could not open or read prints the error in the same
  place, as
  `tick 7: directory file <path>: No such file or directory (os error 2)`.
  The loop admits a reread directory when it repeats the
  one it last admitted, with the same listing (hosts, shards, disks,
  `zone_hold` and `host_roles_max`) and the same report and request keys at
  the same `version`, or its successor: a higher `version` that keeps every
  host it listed, with its instance and zone, and every retired host
  retired. A
  report or request key edit at the same `version` is therefore refused like
  a listing edit; at a higher `version` it is admitted, and the loop forgets
  the report state of each host whose report key changed. A request key
  change alone keeps the host's report state. Otherwise the tick reads `Unobserved` with
  source `Succession`, reads no store record, and names the refusal on
  standard error, behind the tick's number and the tick's status line, by
  its check, and its host where it has one, as
  `tick 7: directory file <path>: refused by succession (Version) ...` or
  `refused by succession (Departed(Host(13)))`. The number in each of these
  lines is the tick that read the file. Where that tick published a
  document, a line and a document of one run belong together where the two
  numbers are equal, wherever the line stands in the journal; a tick whose
  publish or whose closing clock read failed prints the line of a failed
  check, a failed read or a refusal without a status line and can leave no
  document. The loop keeps the
  directory it last admitted, so every later tick is refused the same way
  until the file is one the loop admits. Raise
  `version` with every edit; a restart starts the chain again from the file
  on disk: a new run admits its first directory with no comparison, and
  stops with exit 2 on a file that fails a check. It refuses one file as the
  run before it did: where the state directory's `status.json` reads a
  refusal by succession of the very bytes at the directory file, by the
  document's `sha256`, the new run reads them refused under the same rule,
  states that run's `directory_held` as its own, reads no store record and
  prints `tick 1: directory file <path>: refused by succession (Version) in the run before this one, which held version 7, ...`,
  until the file's bytes are others. Where a `status.json` stands and the
  run could not read it, the run prints the cause in one line that ends in
  `this run keeps no refusal of the directory file from the run before it`,
  and admits its first directory with no comparison. The document has a key
  file's rule of owner and mode, and that cause then stands in a key file's
  words. A file of other bytes is then its first
  directory. The run names each directory it admits on standard error. Its
  first reads
  `directory file <path>: admitted version 7 as this run's first directory, compared with no earlier directory`,
  and each later one that does not repeat the last reads
  `directory file <path>: admitted: version 7 -> 8; zone_hold false -> true; 131 of at most 4096 hosts listed`,
  with the phrases `check` prints for the same change. A tick whose file
  fails a check or is refused by succession prints the lines above and no
  `admitted` line. On the tick whose status first reads a non-null
  `cap_below`, or one of other values, the run names the census cap behind
  that line. Under a configuration with no `population_cap` it reads
  ``tick 8: the directory lists 5 shards and the census cap stays 4, the shard count of the directory this run loaded at its start: the configuration holds no `population_cap`, and the next start takes the directory's count``,
  and under one that holds the member
  ``tick 1: the directory lists 4 shards, above the configuration's `population_cap` of 3: the census adds no shard once it lists 3``.
  The tick whose status reads `cap_below` null again prints
  `tick 9: the directory's shard count is at or below the census cap again`.
- `verdict` validates the same files, reads the volumes of the configured
  zone once through a volume listing it builds as the service builds its
  own, and prints on standard output whether the volume read was complete
  and, for a complete read, each listed volume with its state, its status
  and the zone loop's verdict for it ([Verdict output](#verdict-output)).
  For an incomplete read it prints one line on standard error that names
  the listing's first failure.
  It writes nothing: it opens neither the state directory nor the store
  table, takes no lock, reads no watermark and publishes no status file.
  The `state` path and the
  `table` name of its configuration are checked as words and never opened,
  so it runs beside a running service and on a host where `init` never ran.
  Run it as the service's user, as `init` is run
  (`sudo -u kestrike-reconciler kestrike-reconciler verdict --config ...`):
  the loader takes the directory file and the status key file only from a
  process of the user that owns them, and exits 2 for any other user, root
  included. Leave the files' owner and mode as they are. It is no service:
  the unit never starts it, and it ends after its one read. A run is a
  process of its own: it loads the configuration file as it stands and
  holds no credentials at its start, where a running service keeps what it
  loaded and holds ([Verdict output](#verdict-output)).
- `marks` reads the one watermark file at the absolute path it is given and
  prints its marks on standard output: the line
  `format <version>, marks: <count>`, then one line for each mark, the shard
  records' marks by shard ahead of the pages' by shard and page. A shard
  record's line reads `shard <shard>: version <version>, (g, E) = (<g>, <E>)`
  and, where the mark holds an adopted checkpoint, ends
  `, adopted checkpoint of generation <g>: slot <slot> session <session> capture <capture> units <units>`.
  A page's line reads `page <shard>#<page>: version <version>, fence <fence>`.
  It writes nothing, opens neither the state directory nor the store table
  and takes no lock, so it reads `watermark`, an entry at
  `watermark.displaced` and a kept copy alike. Run it as the service's user
  with the service stopped
  (`sudo -u kestrike-reconciler kestrike-reconciler marks /var/lib/kestrike-reconciler/watermark`):
  it reads a file as it reads an input file, a regular file of root or of its
  own user that neither the group nor others may write, through whatever
  the path resolves to, and a raise that runs beside the read can change
  the file under it. A file it refuses, one longer than a watermark file
  can be, one that does not decode as a watermark and one whose header
  states a format version that the build does not read each end at exit 2
  with one line `file <path>: <cause>` on standard error and no line on
  standard output; the last reads
  `format version <found>, this build reads versions 2 and 3; run the binary that wrote it`.
  A file meets every mark of another, by the rule a start holds an entry at
  `watermark.displaced` to, where it prints a line for each key the other
  prints, with a version no lower, the same `(g, E)` or fence at an equal
  version and none lower at a higher one, `g` compared ahead of `E`, and an
  adopted checkpoint whose generation, session and capture, compared in
  that order, are no lower than the other's, with the same slot and units
  where the three are equal; a line with no adopted checkpoint stands below
  every line with one. The lines show nothing of which file the service
  last wrote.
- `check` reads the candidate file by the checks a tick applies to the
  directory file, its owner and mode included, and compares it by the
  loop's rule, `Directory::follows`, the function the loop's admission
  calls, with
  the file `--prior` names, or else with the file at the configuration's
  `directory` path. The configuration file must parse whole, and `check`
  takes from it its `zone`, its `directory`, its `state` path, its
  `tick_us` and whether
  it sets `population_cap`: it reads no status key
  file and checks no other value. It reads the `format` of each of its three
  files ahead of that file's shape, the configuration's first, then the
  candidate's, then the compared file's: a file of another format reads
  `configuration file: a format other than 2` behind the configuration's
  path, or the sentence on `replacement` for format 1
  ([Configuration file](#configuration-file)), and
  `format N, expected 2 or 3` for a directory file, behind
  `failed a check of the directory file: ` for the candidate and at the end
  of the `uncompared` line for the compared file. A file with no `format`
  reads a parse error that names the missing field in the same places. It
  takes no lock, opens the state directory for one read of its device and
  inode numbers and, under `--prior`, reads `status.json` there once, writes no
  file and sends no request, so it runs beside a running service. Run it
  as the service's user, as `verdict` is run: the loader takes a directory
  file only from a process of the user that owns it. Behind a whole
  comparison that the rule admits it exits 0 and prints two lines on
  standard output. The first opens, behind `candidate <path>: `, with
  `zone <number>; `, the zone of the candidate, which the checks hold to
  the configuration's zone and to the compared file's: compare the number
  with the zone the edit is for, since the reconciler host of another zone
  holds files at the same paths. Behind the zone the line holds the
  phrases of the change with the
  version first and the count of the candidate's hosts last, or that the
  candidate repeats the compared file. The second holds the SHA-256 of the
  candidate's bytes, the digest that `sha256sum` prints for the file and
  that `install` takes. Where the candidate lists disks, their count stands
  behind the zone and ahead of the rest of the first line's text, as
  `zone 1; disks listed: 2; a loop that last admitted directory file ...`; a
  candidate that lists none prints no count:

  ```text
  kestrike-reconciler: candidate /etc/kestrike-reconciler/directory/directory.json.new: zone 1; a loop that last admitted directory file /etc/kestrike-reconciler/directory/directory.json admits it: version 7 -> 8; zone_hold false -> true; host 12 state draining -> retired; host 13 added, active, instance i-0123456789abcdef0, zone 1, partition 3, color 0, report key SHA-256 of its 32 bytes deb0e38ced1e41de6f92e70e80c418d2d356afaaa99e26f5939dbc7d3ef4772a, request key SHA-256 of its 32 bytes bb391415c05e39d77ca17381d3be3f7d0cd5e5332e5a579311adaa0aa62106e9; host 11 report key replaced, SHA-256 of its 32 bytes 3af805c48a2c0ebeed554ca823ab935ac1be570533b651122cf517791fa1561c; shard 2 layout changed, units 64 -> 128; shard 4 added, units 64, slots 3, slot_units 3, entries 64; shard 3 removed; 131 of at most 4096 hosts listed
  kestrike-reconciler: candidate /etc/kestrike-reconciler/directory/directory.json.new: SHA-256 of its bytes e3e8009b5fe9cae44b50423c3064074c4c8de019577af73bc20a69bc8858de5c
  kestrike-reconciler: candidate /etc/kestrike-reconciler/directory/directory.json: zone 1; a loop that last admitted directory file /etc/kestrike-reconciler/directory/directory.json admits it: it repeats version 7, with the same listing and keys
  ```

  Where the candidate adds a host whose `zone` is another than the file's,
  or sets such a host `active`, `check` prints one line more for each such
  host, between its two lines, as
  `kestrike-reconciler: candidate <path>: host 13 is added with zone 2, another zone than the directory file's zone 1`,
  and exits 0 all the same: a directory file may list hosts of other zones.
  The digest's line stays the last, and `install` prints its two lines
  alone.

  A phrase names the version, `zone_hold`, `host_roles_max`, a host added
  with its instance and placement, a host's state, partition, color and
  replaced keys, and a shard added, removed or given another layout, each by
  number, and a disk added with its host, reach and size, removed, or given
  another of the three, by its volume ID. A changed layout prints each value that moved with its old and
  its new one, and an added shard prints its four values. A phrase holds
  no key: beside each added or replaced key it holds the SHA-256 of the
  key's 32 bytes, the bytes that the file's 64 digits spell, so
  `xxd -r -p -- <a private file of the 64 digits> | sha256sum` prints the
  same digest for an approved key, with the key in no command line, and a
  digest of the 64 digits as text is another value. The last
  phrase counts the hosts the candidate lists, retired hosts and hosts of
  other zones included, beside the 4096 a directory lists at most
  (`MAX_HOSTS` in `crates/kestrike/src/failover/zone_loop/directory.rs`).
  A later directory lists every host an earlier one listed, so the count
  of one run of the loop never falls, and a file that lists more than the
  bound fails its check with `refused: TooMany`. A line of `check` whose
  one change is the version reads `; the version alone changed` ahead of
  that count. The run's `admitted` line carries the
  same phrases, so the digests reach the journal. A digest confirms a key
  to a reader who holds that key and shows where two entries hold one
  key. A reader without the key finds it only by hashing candidate keys,
  2^255 trials on average for 32 uniformly random bytes. The directory
  checks admit any 32 bytes as a key, so the digest of a key drawn from a
  small set names that key to a reader who can list the set: the digest is
  printed on the premise that each key is drawn at random. The loop
  admits more than an edit rule allows, a removed
  shard or a host set from `draining` back to `active` among it, and the
  phrases show what the edit changed. A start applies one check more than a
  tick or `check`: with no `population_cap` in the configuration it refuses
  a directory file that lists no shard (`Zero(PopulationCap)`).

  Where the configured path holds no entry and the command line gives no
  `--prior`, the candidate is the zone's first file. `check` exits 0 and
  its first line lists the whole candidate, each host with the digests of
  its two keys and each shard with its layout:
  `zone 1; no directory file stands at <path>, so the candidate is compared with no earlier directory and passes the directory file's checks: version 1; zone_hold false; host_roles_max 10; host 11 listed, active, instance i-0123456789abcdef0, zone 1, partition 1, color 0, report key SHA-256 of its 32 bytes <digest>, request key SHA-256 of its 32 bytes <digest>; shard 1 listed, units 64, slots 3, slot_units 3, entries 64`.
  Hold every value of that line to the approved one: each later version
  keeps a host's instance and zone and keeps a retired host retired, so no
  later edit sets right a wrong instance, two instances exchanged or a
  host listed `retired`. The line states the checks that ran: the
  directory file's own. A start applies the configuration's checks as
  well, and of those `check` and `install` make one for a first file and
  under `--uncompared`: a candidate that lists no shard, under a
  configuration with no `population_cap`, is refused with the words
  ``a start that reads it as its first directory refuses it (`Zero(PopulationCap)`)``.
  The configured path counts as holding no entry only where its parent
  opens as a directory and that directory holds no entry of the path's
  last name. A link there whose target is absent, a missing parent and a
  path that ends in `/` or `.` leave the candidate uncompared.

  `check` and `install` refuse a candidate that sets a host to `retired`,
  in a change, in an added host or in a first file, unless the command
  line names that host with `--retire <host>`, once for each such host.
  A first file and a candidate under `--uncompared` are compared with no
  earlier directory, so each host they list `retired` takes the word.
  They also refuse a `--retire` that names any other host. The refusal
  names each host:
  ``refused by the retirement rule: it sets host 13 to `retired` and no `--retire 13` names that host; every later directory keeps a retired host retired``.
  Where the candidate is compared with an earlier directory, the
  configured file or the kept copy of `--prior`, both commands also read
  the state that directory lists for the host. A host it lists `draining`
  is retired under `--retire <host>` alone, which is the planned road:
  [RB-host-replacement](../runbooks/failover/RB-host-replacement.md) drains
  the host in step 1 and retires it in step 4. A host it lists `active`,
  and a host it does not list, is refused unless the command line names
  the host a second time with `--lost <host>`:
  ``refused by the retirement rule: it sets host 12 to `retired`, which the compared directory does not list `draining`, and no `--lost 12` names that host; every later directory keeps a retired host retired``.
  So a retirement that carries the number of a serving neighbour in the
  edit and behind `--retire` stops at the neighbour's `active`. `--lost`
  is the word for a host that was lost with no drain and whose instance
  reads terminated. Neither command reads an instance, so the first line
  then holds one phrase more, ahead of the count, which names the instance
  that the directory lists for the number:
  ``host 12 is retired with no drain under `--lost 12`, the word for a host whose instance i-0123456789abcdef0 reads terminated; this command reads no instance``.
  Hold that instance to the one whose end was read. Both commands refuse a
  `--lost` that names any other host, and the refusal names the cause. For
  a host that the candidate does not set to `retired` it reads
  ``refused by the retirement rule: `--lost 12` names a host that it does not set to `retired`; every later directory keeps a retired host retired``.
  For a host that the compared directory lists `draining` its middle part
  reads
  `` `--lost 12` names a host that the compared directory lists `draining`, which `--retire 12` alone retires ``,
  and for each `--lost` under a first file or `--uncompared`
  `` `--lost 12` names a host where the candidate is compared with no earlier directory, which lists no state for it ``.
  One refusal holds every part of both rules that the command line fails.
  The directory file lists hosts and shards and no owner, and neither
  command reads the store, so neither knows which shards a host owns:
  `--retire` is asked for every retirement, and the state that the compared
  directory lists is the one fact of a host that they read. A host that is retired while it owns a
  shard of single reach leaves that shard with no owner that can act: its
  row of the status document takes the blocker `OwnerRetired`, unless an
  earlier rule names another. No alarm fires for it while that host goes on
  reporting that its owner serves. `shard-unserved` pages once its clock has
  passed the default bound of 1,083 s. The clock starts with the first status
  that reads the shard down. At a `tick_us` of 10 s the last of those reports still reads fresh at 30 s, so that status is the fourth behind it, at 40 s, and the 113th
  is the first past the bound: an example, for a shard with no clock from before that each of those ticks judges down on fresh evidence, another host's fresh report or the owner's host read lost and down. A tick without it, as one whose survey does not read, starts no clock and pauses one that runs, and one kept from an earlier outage pages sooner (`Clocks` in `crates/kestrike/src/failover/zone_loop/unserved.rs`). So read
  the shard records that name the host owner ahead of the retirement, as
  [RB-host-replacement](../runbooks/failover/RB-host-replacement.md) step 4
  does.

  `--uncompared` admits a candidate over a compared file that fails a
  check, as a unit stopped at its start over such a file needs. The first
  line then reads, behind the zone, the `uncompared: ...` words below, then
  ``; under `--uncompared` the candidate is compared with no earlier directory and passes the directory file's checks: ``
  and the candidate's whole listing. Over a compared file that passes its
  checks, and over a configured path with no entry, the word is refused,
  and so is the word beside `--prior`: a kept copy that is missing or
  fails a check admits nothing.

  Under `--uncompared` both commands compare what the failing file lets
  them read. Where its format, its shape and its values read, as in a file
  whose listing fails a check, a file of another zone and a file that
  lists `disks` under format 2, they hold the candidate to its hosts, its
  shards, its `zone_hold` and its `host_roles_max`.
  Every host that the failing file lists stays listed, a host that it
  lists twice among them. Every listed host but the one that the file's
  error names keeps its row, which is its instance, zone, partition, color
  and state, and keeps its report key and its request key. The candidate
  lists no host beside those, apart from the host that the error names.
  Every shard that the failing file lists stays listed, one that it lists
  twice among them, every shard but the one that the error names keeps its
  layout, and the candidate lists no further shard. `zone_hold` stays as it
  is, and so does `host_roles_max` where the error does not name it.
  The refusal names each host, shard and value with what changed:
  ``refused: under `--uncompared` a candidate keeps every host and every shard that directory file <path> lists, with its row and its keys, and the file's `zone_hold` and `host_roles_max`, and changes only what the file's error names; it changes the instance of host 11; the error reads: refused: DuplicateInstance(Host(13)): host 13 names the instance of a lower-numbered host``,
  with `it leaves out host 13` for a host whose row is gone and
  `it adds host 14` for a further one, `it leaves out shard 2`,
  `it changes the units of shard 1` and `it changes zone_hold`. So the
  instance that the error's host shares goes to no other host, and no host
  and no shard leaves the listing: the loop gives a shard that its
  directory leaves out no row, no takeover and no alarm. The rows of
  `disks` are compared with nothing here, so hold them to the file as
  found by the printed listing. A failing file whose format, shape or values do not read, and one
  that fails a check of the file itself, is compared with nothing.

  A repair's `version` lies above the `version` of the file at the
  configured path, under `--prior` and under `--uncompared`, wherever that
  file's values read:
  `refused: it has version 6, and a repair takes a version above 6, the version of directory file <path>, which it replaces`.

  `--prior <file>` takes `--prior-sha256 <digest>` beside it, the SHA-256
  that `install` printed for that kept copy when it made it, and both
  commands refuse a kept copy whose bytes have another. The word stands
  for a configured file that the running loop refuses, and both commands
  hold the copy to that loop. They read `status.json` in the
  configuration's `state` directory once, as a private file of the
  service's user, through a link where one stands at the name, and print
  of it numbers, an outcome word and digests of 64 hexadecimal digits
  alone. They take the copy only where all of these hold:

  - the document is of format 14, the first that states both members
    and the one format that this build reads (`--version` prints
    `family=status.json reads=14-14 writes=14-14`), of the configuration's `zone`,
    and its `run.directory` is the configured path;
  - its `observed_at_us` lies at most three tick periods behind the
    command's reading of the wall clock and not ahead of it, with
    `tick_us` from the configuration (10 s where it names none);
  - its `directory_read` reads `refused`, and the `sha256` there is the
    SHA-256 of the bytes at the configured path, or reads `null` where
    no file at that path reads for the command either;
  - its `directory_held` states the SHA-256 of the kept copy's bytes.

  Every other state is refused at exit 2 with one line that opens
  ``refused: `--prior` takes the copy of the directory that the running loop holds while it refuses its directory file, and``.
  It goes on with `the status document <path> is absent`; with
  `is of format <n>, and this build reads format 14 to 14` under a loop of
  another build; with
  `is late` and both times in microseconds; with the outcome and both
  digests, as
  ``the status document <path> reads `refused` and its loop holds version 5, SHA-256 <digest>; the bytes of <kept copy> have SHA-256 <digest>``,
  where the document reads another outcome or its loop holds other bytes;
  or with
  `the tick of the status document <path> refused bytes of SHA-256 <digest>, and <directory file> holds bytes of SHA-256 <digest>; a document of a later tick reads the file as it stands`.
  So an older kept copy, the copy of a refused file and any copy over a
  file that the loop admits are refused, and the kept copy of an edit
  that `install` made and the loop refuses is taken. The commands read no
  unit: a document that a run wrote inside those three tick periods counts
  where that run has ended since, so the procedure's reading of the unit
  stays ([Editing the directory file](../runbooks/failover/README.md#editing-the-directory-file)).

  Both commands refuse a configured path whose parent is the state
  directory or is reached through it, by device and inode number, with
  the line `init` and `run` print for an input there
  ([State directory](#state-directory)). An absent state directory is
  compared with nothing, and one that stands and cannot be read refuses
  the command. Under `--prior` an absent state directory holds no status
  document, and the command is refused for that.

  Every other outcome exits 2 with one
  line on standard error: a refused command line, with the usage; a
  configuration file that fails its read, behind its path; and behind
  `candidate <path>: `, `failed a check of the directory file: ...` for a
  candidate that fails one, its zone included,
  `uncompared: it passes the directory file's checks, and directory file <path> fails one: ...`
  where the compared file fails one,
  `refused by succession (Version) over directory file <path>; ...` in the
  run's words for that refusal, the retirement rule's line,
  ``refused: `--uncompared` admits a candidate over a compared file that fails a check, and <path> holds no such file``,
  and the refusals of `--prior`, of a repair's rows and version and of a first file that a start refuses.
  The running loop compares a reread file
  with the directory it last admitted, which it holds in its process.
  While the loop holds the configured file, `check` without `--prior`
  decides as the next tick does. While the loop refuses the file on disk,
  it still holds the directory it last admitted, so compare a repair with
  a kept copy of that content through `--prior`: without it a correct
  repair of a `Reassigned` or `Rezoned` refusal reads refused, and a
  configured file that fails a check leaves every candidate uncompared.
  The status document names that content as `directory_held`
  ([Status output](#status-output)).
  After a restart, the content to keep is the one the run's first
  `admitted` line names. `check` of the configured path behind the rename
  compares the file with itself, so run it ahead of `install`.
- `install` makes the edit of the directory file in one process, and no
  shell and no other program renames that file. It stops ahead of every
  write where the configuration's `directory` is another path than
  `--directory` names, the path the edit was approved for. It takes an
  exclusive `flock` on the file `--lock` names and one on the directory
  that holds the configured file, each without waiting, and holds both to
  its last sync. Under them it reads the candidate once and stops where
  those bytes have another SHA-256 than `--sha256` names, reads the
  configured file through the directory it holds open, and judges the
  candidate by the function `check` calls, under the same `--prior`,
  `--retire`, `--lost` and `--uncompared`. It judges against the configured file as
  it stands and not against the file `check` read: it refuses a candidate
  that does not follow that file, as one made from the file before an
  equal or higher version, and it admits a candidate that still follows
  an edit installed in between, whose line then names that edit's change
  as undone. A procedure whose approval rests on the compared file holds
  the lock from `check` through `install` and hands it over as below. The
  lock covers no change of the configuration's `directory`: `check` compares
  with the file that the configuration names at that read, so the procedure
  goes on only where the first line of `check` names the approved path as
  the directory file last admitted.

  `install` puts no file of the caller's in place. It writes the former
  file's bytes and the candidate's judged bytes each into a file of its
  own, made with no name in the configured file's directory at mode 0600,
  and syncs each through the descriptor that wrote it. It gives the copy
  of the former file the name `<directory>.kept.<digits>`, the first 8
  digits of the SHA-256 of the former file's bytes, or that name with
  `.1`, `.2` and so on where the name is taken: it never reuses, replaces
  or removes an entry that stands. It syncs the directory, gives the new
  file the name `<directory>.install.<its process number>`, renames that
  name over the configured one and syncs the directory again, so a crash
  at any point leaves the former file or the new one whole at the
  configured name on a file system that honors the syncs. Where the
  configured path holds no entry, `install` links a first file in place,
  ahead of the first `init`, which fails where an entry stands, and keeps
  no copy. A former file that fails the private rule only by its mode or
  owner is copied under the rule for an input that holds no key, so a
  repair under `--prior` or `--uncompared` keeps it; one that fails its
  read otherwise stops the install. Behind the rename it prints `check`'s
  first line and then what it did:

  ```text
  kestrike-reconciler: candidate /etc/kestrike-reconciler/directory/directory.json.new: zone 1; a loop that last admitted directory file /etc/kestrike-reconciler/directory/directory.json admits it: version 7 -> 8; zone_hold false -> true; 131 of at most 4096 hosts listed
  kestrike-reconciler: candidate /etc/kestrike-reconciler/directory/directory.json.new: installed as directory file /etc/kestrike-reconciler/directory/directory.json, SHA-256 of its bytes e3e8009b5fe9cae44b50423c3064074c4c8de019577af73bc20a69bc8858de5c; the former file stands as /etc/kestrike-reconciler/directory/directory.json.kept.1646ccdc, SHA-256 of its bytes 1646ccdc3a0e8c5b0f1d2f0c9a6e4b7d8c5a3f2e1d0c9b8a7f6e5d4c3b2a1f0e
  ```

  Record the kept copy's path with that digest: a repair gives both to
  `--prior` and `--prior-sha256`. The candidate stays at its name for the
  caller to remove. A second run with the same candidate, behind a stop
  or a kill, judges it again: behind the rename it reads
  `it repeats version N`, writes the file anew and syncs the directory,
  and each run keeps a copy under the next free name. A run that a kill
  ends between its two last steps can leave its
  `<directory>.install.<process number>`, mode 0600 and whole, which a
  person removes; the copies a person no longer needs are removed the
  same way. `install` writes the configured name, kept copies and its
  staging name in the configured file's directory, and nothing else. It
  opens the state directory for one read of its device and inode numbers
  and, under `--prior`, for one read of `status.json`,
  sends no request and signals no process: the running loop reads the new
  file at its next tick and names it in its `admitted` line.

  The lock file must stand as a regular file of its own: `install` opens
  it for reading, creates no file there, and refuses a lock path that
  names the candidate or the configured file. Give it an owner and a mode
  under which only the operators and the service's user open it, since
  any account that opens it can hold the lock. A caller that holds the
  lock on a descriptor of its shell gives that descriptor to `install` as
  standard input (`<&9`). Where standard input is the lock file,
  `install` takes the lock through it, and the lock stays with the caller
  when `install` ends; with any other standard input it opens the file
  itself and a lock that the caller's shell holds stops it. Two installs
  that are handed one descriptor are held apart by the directory's lock,
  which each takes on an open of its own, as are two zones whose
  directory files share a directory, for the time of one install. Both
  locks hold apart processes that take them and no other writer. Run
  `install` as the service's user, as `check` is run. Each stop prints one
  line on standard error behind `candidate <path>: `, which says what the
  configured name holds, and exits with the status [Exit codes](#exit-codes)
  gives it: 2 for each refusal of `check`, for another destination and for
  a lock file that cannot be taken as one, 6 for a lock another process
  holds, 7 for another digest, 9 for a failure up to the placing of the
  new file, and 10 where the new file was put in place and the run could
  not confirm it. A file size limit below a file's length ends the write
  with `File too large` at exit 9 and by no signal.
- `format-set` prints the format set the build of its executable declares,
  in the form `kestrike-inspect format-set` prints its own: the line
  `format-set=1`, the line `executable-sha256=` with the SHA-256 of the
  file the kernel started, which is the program's executable where the
  program is started by that executable's path, as 64 lowercase
  hexadecimal digits, then
  one line `family=<name> reads=<low>-<high> writes=<low>-<high>` for each
  format family, in the order of `Family::ALL` in
  `crates/kestrike/src/failover/rollout/formats.rs`, with the versions that
  build reads and writes, each bound a decimal number
  (`set_text` in `crates/kestrike/src/version.rs` writes the text). It
  reads no configuration and no file a configuration names, opens neither
  the state directory nor the store table, takes no lock and sends no
  request, so a user who may read and execute the executable runs it, on a
  host that shows the kernel's process files at `/proc`, beside a running
  service and on a host with no configuration. Once the program's startup
  is done it exits 0, or 2 where it
  could not read its executable, and then prints no set, or could not
  write its set; one line on standard error,
  `kestrike-reconciler: format-set: ` and the cause, says which. The
  status stands whether or not that line went out, and the line is a best
  effort: a process that cannot prepare the writer of its line, or whose
  standard error does not take it, prints none. Where the startup's step
  for the core limit or for the file size signal's action fails, the program first
  writes that step's line, `kestrike-reconciler: core limit: <error>` or
  `kestrike-reconciler: signal handlers: <error>`, to standard error
  and exits 1 once that write returns,
  with no set, for this word as for every command. A word
  behind `format-set` is a refused command line: exit 2 with the usage and
  no set, except `--version` and `-V`, which answer the version. The set
  is the one the command's build declares, under the digest of the file
  the kernel started: it does not
  say which build a running service runs. `kestrike-inspect format-compare`
  reads two such sets from files, and `kestrike-inspect formats compare`
  reads two files of such sets, a listed file and then a printed file.
- `running-file` names the file that the unit's main process executes at
  the word's read and each executable its deployment can start. It takes
  `--kept <file>` any
  number of times, each with the absolute path of a kept executable, and
  no configuration. It asks the service manager twice, by
  `/usr/bin/systemctl show -p ActiveState -p MainPID -p InvocationID -p ExecStart kestrike-reconciler`
  under an empty environment and with no standard input, and reads the
  SHA-256 of `/proc/<pid>/exe`, the file that the unit's main process
  executes at the read, between the two replies. For a unit whose main
  process is the program itself, as the shipped unit's is, that file is
  the one the service was started from. The shipped unit is `Type=exec`:
  the service manager reads it `activating` until the process's `execve`
  of the program has succeeded (`systemd.service(5)`), and the word
  prints a digest for an `active` unit alone. A unit of `Type=simple`
  reads `active` from the manager's fork on, so in the instant ahead of
  the `execve` its main process can still execute the service manager's
  own file, and the word then prints that file's digest at exit 0. Where
  the main process executed
  another file under the same invocation the line states that file, and
  where it is a wrapper that runs the program as its child the line
  states the wrapper's file, or its interpreter's. It prints one line for
  the running
  file, one for the file at the path the unit starts, which it takes
  from the `ExecStart` of the second reply, and one for each kept file,
  in the command line's order:

  ```text
  running invocation=<id> pid=<n> executable-sha256=<digest>
  can-start from=unit executable-sha256=<digest> path=<path>
  can-start from=kept executable-sha256=<digest> path=<path>
  ```

  A digest is 64 lowercase hexadecimal digits. A path is printed in the
  escapes of Rust's `escape_ascii`: a backslash, a single quote and a
  double quote stand behind a backslash, a tab, a carriage return and a
  line feed read `\t`, `\r` and `\n`, and every other byte outside
  printable ASCII reads `\x` and its two lowercase hexadecimal digits.
  The `running` line holds the digest, the invocation and the process ID
  only where the two replies are equal byte for byte and read
  `ActiveState=active`, a `MainPID` above 0 and an `InvocationID` of 32
  lowercase hexadecimal digits. A digest that was not read reads
  `executable-sha256=unread cause=<cause>`, the cause on one line, with
  the path behind it where the word knows one, and the `running` line
  then names the invocation and the process ID only where the two
  replies hold. The running file reads `unread` where the two replies
  differ, where the unit is not active (`cause=ActiveState=inactive`),
  where the system refuses the read of `/proc/<pid>/exe`, with the
  system's error as the cause, and where the service manager's program
  gave the word no output, ended with a status other than 0 or printed a
  reply outside UTF-8, with a cause that names the program. A program
  that gave no output reads `cause=/usr/bin/systemctl: <error>` with the
  system's error: it did not start, or the word's read of its output or
  its wait for its end failed behind a start that held, as the wait does
  where the word's process ignores `SIGCHLD`. The unit's line
  reads `unread` where the second reply names no single path, and a
  file's line where its path is absent, is a symbolic link or names no
  regular file: the word follows no link at a path's last name, and it
  follows one above it. Behind a line that reads `unread` the word still
  reads every other file it can name. No line holds a time, so a second
  run prints equal lines while the same invocation runs, its main process
  executes the same file and no file
  changes. It starts no file that it names and no program but
  `/usr/bin/systemctl`, for which it searches no `PATH` and on whose time
  it sets no bound. It writes no file, takes no lock, opens neither the
  configuration nor the state directory and sends no request to the
  store, so it runs beside a running service and on a host with no
  configuration. Run it as the service's user
  (`sudo -u kestrike-reconciler kestrike-reconciler running-file --kept ...`)
  or as root: the kernel checks the word's read of the process's link,
  and a read that it refuses prints `unread` on the `running` line with
  the system's error, while
  the other lines read as they can. It exits 0 where every digest was
  read and standard output took the lines; 1 where a digest reads
  `unread`, or where standard output refused the lines, with the line
  `kestrike-reconciler: standard output: <error>`; and 2 for a refused
  command line, ahead of any read: a relative path, a path given twice,
  also in two spellings that are equal as paths, a `--kept` with no path
  behind it and any other argument, except `--version` and `-V`, which
  answer the version. Use what standard output holds behind an exit 0.
  Behind an exit 1, use it only where it holds the `running` line, the
  unit's line and one line for each kept path the command line names,
  each ended by a newline: a write that standard output refused can
  leave a first part of the lines there, and the status is 1 for it as
  for a digest that reads `unread`. Where a line is missing or cut, run
  the word again. The two replies bind the
  running file alone: a file at a path can be replaced between a reply
  and the read of that path. The kept files are the ones the command
  line names, so the word cannot show that the list is complete. It
  reads no declared set: a file's set is that file's own `format-set`,
  held to the word's line for the file by the digest that both print.
  No case of the tree asks a service manager: each scripts the replies,
  so no case shows the word's reading of a real unit.
- `sealed` validates the same files as `verdict`, reads `status.sealed` of
  the configured state directory and prints on standard output the zone
  part of the status that file holds, the part of the configuration's
  `zone`: the object that `status.json` prints as `part`
  ([Status output](#status-output)), as JSON under the field names and
  labels of `crates/kestrike/src/failover/report/status_contract.json`.
  With `--field <name>` it prints that one member's JSON on one line.
  `<name>` is a field as the contract writes it, `zones.<path>`, as
  `zones.gate.state` or `zones.blockers.store-unavailable`. Under a gauge,
  `used` and `limit` are names, and a member below a gauge that reads
  `null` prints `null`. `zones.rows` prints the rows whole, and no name
  stands below it. The command line is judged first: a name of no field
  ends 2 with the usage ahead of any read. The word hands the file's bytes
  to the status reader under the `writer` of the configuration and the key
  of its status key file, so the part it prints is that of a status whose
  tag verifies, which the `part` of `status.json` does not show. Each run
  reads with a reader that keeps nothing, so it accepts the same status
  again. It writes nothing: it takes no file lock and no lock of the state
  directory, opens that one file by its path and no other entry, opens no
  store table and sends no request, so it runs beside a running service,
  whose publish replaces the file whole by a rename. Its loader builds the
  zone's listings to check the zone's name, as the loader of `verdict`
  does: it makes their clients and drops them inside the process and sends
  nothing. Run it as the service's user, as
  `verdict` is run
  (`sudo -u kestrike-reconciler kestrike-reconciler sealed --config ...`):
  the loader takes the directory file and the status key file only from a
  process of the user that owns them, and `status.sealed` is read as a key
  file is, one of that user that grants its group and others nothing. It
  exits 0 for a status it accepted and printed. An exit 1 is one of two
  ends, and its one line on standard error says which. In the first the
  word refused its input and wrote nothing to standard output: the file is
  absent (`the state directory holds no status.sealed`, as before the
  first publish in a state directory that holds no seal of an earlier run,
  and behind a tick whose seal failed), it cannot be read
  (`the state directory's status.sealed could not be read (<cause>)`),
  the reader refuses it
  (`the state directory's status.sealed does not verify as a status of this run's writer (<refusal>)`,
  with `Tag` for bytes that do not verify under the key, `Writer` for a
  status of another writer than the configuration's and
  `Schema { found: <n> }` for a schema the build does not read), or
  the accepted status holds no part of the configuration's zone
  (`the state directory's status.sealed holds no part of zone <zone>`).
  In the second standard output refused the answer: the line reads
  `kestrike-reconciler: standard output: <error>`, and standard output can
  hold the answer's first bytes, as a file at its size limit does. A
  refusal's line describes the file that was refused and is no answer of
  the word: the reader takes the schema number and the writer that a
  refusal names from the file ahead of its tag's check, so neither says
  what the running service sealed. Take the schema and the writer of a
  running service from its own invocation, the `status_schema=<n>` line
  and the `writer=<n>` of its first line in the unit's journal, and the
  schema that an installed file seals from its `--version`
  ([The sealed status's schema](#the-sealed-statuss-schema)). It exits 2
  for a refused command line or configuration. A start that ends ahead of
  the word ends otherwise: the CPU check exits 126 with its line, a start
  that cannot set the core limit or the file size signal's action exits 1
  with that step's line, and `sudo` ends by its own status with a line of
  its own. Use what standard output holds behind an exit 0 alone, and
  discard it behind every other exit.
- `report` validates the same files, reads the directory file once more
  for its report keys, which a loaded configuration does not keep, and
  reads the host report file at the absolute path it is given: an input
  file as the configuration file is, of at most 93,163 bytes, the longest
  report. It hands the bytes to the report reader under the report key
  that the directory file holds for the host in the report's header, and
  prints the report on standard output as JSON in the form of the cases of
  `crates/kestrike/src/failover/report/contract.json`: the header
  (`schema`, `writer`, `sequence`, `sealed_at_us`), the host part, each
  entry under `entries` and each second owner under `second_owners`, by
  the contract's field names and labels. An unavailable gauge reads
  `"unavailable"` there, where the zone part reads `null`. It prints no key.
  It opens no state directory, takes no file lock, writes nothing and
  sends no request. Run it as the service's user, since the loader reads
  the directory file. It exits 0 for a report it accepted and printed. An exit 1 is one of two ends, as for `sealed`.
  In the first the word refused the report file and wrote nothing to
  standard output: its one line on standard error reads
  `report file <path>: <cause>`, where the cause is
  the read's own for a file that is absent or refused as an input
  (`No such file or directory (os error 2)`, `the path is not absolute`,
  `larger than 93163 bytes`), and
  `does not verify as a report of a host the directory lists (<refusal>)`
  for bytes the reader refuses, with `Writer` for a host the directory
  file holds no report key for, `Tag` for bytes that do not verify under
  that key and `Schema { found: <n> }` for a schema the build does not
  read. Such a line describes the file that was refused, from a header
  that the reader takes ahead of the tag's check, and says nothing of the
  host that wrote it. In the second standard output refused the answer:
  the line reads `kestrike-reconciler: standard output: <error>`, and
  standard output can hold the answer's first bytes. It exits 2 for a
  refused command line or configuration and for a
  directory file that the second read refuses, on the loader's line for
  that file. The second read holds the file to the loader's checks, its
  zone among them, so a directory file that was replaced behind the load
  by a valid one of another zone ends 2 with
  `directory file: <path>: zone <n>, the configuration's zone is <m>`. A
  start that ends ahead of the word ends as for `sealed`, and what
  standard output holds counts behind an exit 0 alone. On this tree no production binary seals a host report, so no host
  report exists outside a lab build, whose supervisor, where it built its host
  agent, seals one each second into the file `report` of its state directory:
  the cases run the word over the contract's sealed fixtures.

`init`, `run`, `verdict`, `sealed` and `report` check the configuration file, then the
directory file, then
the zone values, then the status key file, then that the zone name extends
the region's name, and stop at the first failed check, which the error
message names. A line on the directory file or on the status key file
holds that file's path behind its label, as
`directory file: /etc/kestrike-reconciler/directory/directory.json: ...`. A
`directory` or `status_key` value that is no absolute path names no file:
its line reads `directory file: the path is not absolute`, or
`status key file: the path is not absolute`, and holds no path. Every input file must be a regular file that belongs to root
or to the service's user and that neither its group nor others may write.
The checks read the opened file; protect the directories above it so that
only root or the service's user can replace an entry.

Capture the standard error of a `check`, `install`, `init`, `run`,
`verdict`, `sealed` or `report` started
by hand in a fresh file that only the operator can read, and record and send
a refusal line as
[step 2 of RB-control-plane](../runbooks/failover/RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage)
does for a `verdict` run: a refused configuration by its exit status and its
opening words alone. From this build on the `configuration file: ...` line
quotes no value of the file that `--config` names: it states a data error
by its kind and its place, as `a value of the wrong type at line 3 column 14`,
and names an unknown field by the name the file gives it, so a path that
names the wrong file makes the line print a member's name of that file. Its
line on a file of another format, format 1 apart, and each
`zone configuration refused:` line print no number of the file, and
[Configuration file](#configuration-file) states what a line still takes
from the file. A
name that holds a control character, such as a line feed, or that takes the
text past 4,096 bytes, is not printed: the line reads
`an unknown field at line L column C`. The command line is held to the
same rule: an argument that holds a control character is refused with exit
2 and `an argument holds a control character`, so no `--config`,
`--candidate` or `--prior` path splits a line. A
line that an earlier build wrote prints the parser's message, which can
quote a value, as `invalid type: string "...", expected u64`, and a journal
can hold such lines: the rule above stands for a line that carries the
words `invalid type`, `invalid value` or `unknown variant`, and for a line
whose build is not known. A line on the
directory file or on the status key file quotes none of its file's text.

`kestrike-reconciler --version` prints the build it is. `--version` or `-V`
at any place on the command line, and `version` as its first word, answer
ahead of every check above and read no file. The answer is
`kestrike-reconciler <revision>` on standard output, then one line for each
format the binary declares for `--version`,
`family=<name> reads=<low>-<high> writes=<low>-<high>`,
with `reads=` for a format it reads and `writes=` for one it writes, each
with the lowest and the highest version: the store records its survey
decodes, the watermark, the host report that its word `report` reads, and
its own configuration, directory,
`status.json` and `status.sealed`. It exits
0. A build whose command gave no `KESTRIKE_SOURCE_REVISION` prints
`kestrike-reconciler unrecorded` in the first line's place, names the
variable on standard error and exits 1; the help of `kestrike-bind` gives
the build command that records the revision.

### Tick timing

The loop reads `CLOCK_BOOTTIME`, which counts the time the host spends
suspended, for each tick's time and for its sleep, so a suspend reads as
elapsed time and a listing read outside the listing gap of the one before
restarts the zone's dwells and error runs, as
[A tick that runs over](#a-tick-that-runs-over) states. `tick_us`
is the least spacing between tick starts: a tick runs its two EC2 listings
of up to 10 s each and then its store calls in series, each call of up to
16 reads of up to 1 s each, so a large zone or a slow endpoint makes a tick
longer than `tick_us`, and the next tick then starts at once. A read takes its
endpoint's addresses from the answer its client keeps for 30 s and renews
from an age of 5 s, so it waits for a name lookup, inside its own
deadline, only where the client keeps no such answer
([Name service and network path](#name-service-and-network-path)).
[A tick that runs over](#a-tick-that-runs-over) counts a tick's store
reads. For `debt_max_us` from
its first tick, a new loop adds the restart read of ATTACH-DEBT
(`crates/kestrike/src/failover/zone_loop/plan.rs`) to each tick whose
volume listing read and whose store reads all answered
(`Observation::answered` in
`crates/kestrike/src/failover/zone_loop/observe.rs`): the census read
returned a census or its absence, and each shard's record reads, each
volume record lookup and each receipt reread returned a record, an absence
or bytes that do not decode. A census that does not decode leaves the
store reads unanswered. On each such tick the read takes the record of
each due volume: a listed volume that carries a layout tag, or one
that an earlier tick left unread, that the tick read in no shard's
records. [A tick that runs over](#a-tick-that-runs-over) counts the reads
of such a pass. The loop remembers one answer of a pass: a volume whose
record read `retired` or `deleted` is due no more until a complete listing
leaves the volume out, since a volume record's state only advances and
such a record starts no debt. A listing that fails ends nothing of that.
Each such tick of that time reads every other due
volume again. A due volume that a tick
does not read stays due until a tick reads it, also where a later listing
states no layout for it: a volume whose read fails, each due volume of a
tick whose store reads did not all answer or whose volume listing failed,
and a volume whose attach record write by the loop returned an error
behind which it can still commit, or met a record that an earlier write
can have changed: a record that conflicts with the write, at the write's
own read of it, or a version condition that the store refused. Behind
either of those two answers the volume stays due and the loop starts no
debt: the answer can be the commit of an attach record write that an
earlier run of the service left pending, of which the new run holds no
debt, and the restart read then reads the record again and charges the
host its attach event names, by the rule it applies to every due volume.
The loop's attach record write starts
the volume's debt on its host at the write where it returns `Ok` or an
error behind which it can still commit, so a write that commits behind a
later read stays charged until the debt's evidence or its bound ends it.
A write that sent nothing or
that the store refused, behind a failed read of the record or a record
that conflicts, leaves the debts as they stand. So does a write whose
call ended before its first request byte, at the credential refresh or
at the connect: the store client returns it as refused
(`Refusal::Unsent`), and an error behind which a write can still commit
is one whose request may have reached the store. The
plan leaves that debt out where it places the same volume again, on the
host the debt charges: a write that returned an error and did not commit
keeps that host's slot for its retry, and every other attachment on the
host counts the debt. The plan leaves the debt out for one retry: behind
a second write that can commit, planned while the first debt charged, the
volume's debt counts for its
own placement as well, until the debt's evidence or its bound ends it. A
write of a second reconciler starts a charge at one of three points. A
survey that reads its record as the loop admits it for a debt, at `fresh`
with that one attach event, starts the debt for a shard of shared reach
where the loop holds no entry of the volume for that host: a survey
starts none for a shard of single reach, and an entry that names the host
stays as it stands, past its bound as well. The restart read starts the
debt in one of two ways, each from a due volume whose record reads as
the loop admits it for a debt and names a shard. Where the directory
omits that shard, the pass reads the shard's records, and for a shard of
shared reach that read starts the debt of the volume that its pending
receipt names as created, where that volume's record reads so, whether
or not that volume was due. Where the shard's records count as unread
for the due volume, that volume's own record starts its debt: for a
listed shard of shared reach where the pass's reread of the receipt
names the volume as created or fails, which can be in the tick the write
landed in, and for a shard, listed or omitted, whose records failed to
read. The loop's own attach record write starts the debt
where it returns `Ok` with no write, over the identical event of the
second reconciler. A write
that reaches none of these three, as where the record is rejected or
takes a further event ahead of each of them, is charged at no tick. A
debt that one of them has set stays until its evidence, a read of the
shard's records with no pending receipt that names the volume, or its
bound ends it, whatever the record
reads later. Inside the loop's first `debt_max_us`, a tick's read of the
shard's records ends no debt of a volume for which that tick's pass
counts those records as unread, as where its reread of a listed shard's
receipt names the volume as created or fails: that debt stands on the
tick unless its evidence ends it, and its bound ends it as it ends every
debt. While the read is owed in that time, the plan
gives no new attachment slot. A replacement with no attach event waits,
and so does a standby start, at every attachment gauge: one that needs a
new attachment slot, and one whose attach the volume record already holds.
The read is owed from the loop's start until a tick reads a volume
listing, and then on each tick that leaves a due volume unread while the
loop holds no debt for it.
Where a volume's record reads, holds one attach event of a volume that has
held no tenure (`reconcile::unused`), and names a shard whose records are
unread, the loop starts that volume's debt: the host of that attach event
owes one attachment slot until the debt's evidence or its bound ends it,
or until a later read of the shard's records shows no pending receipt that
names the volume. The read of a tick whose pass counts those records as
unread for the volume again ends no debt of it. A tick that takes longer
than `tick_us` is named on standard
error with its duration, unless the run ends in that tick ahead of the
line, at a withdrawn store client, a failed publish or a failed clock
read for the tick's end. That duration is the same
duration its `status.json` reads as `ended_us - observed_us` with
`overran` true; [A tick that runs over](#a-tick-that-runs-over) gives
each line the run prints on a tick's timing. No deadline bounds a whole
tick, and the run reads a stop request between two ticks and in its wait
for the next, at no read of a tick: a stop ends the run behind the tick in
progress where that tick ends inside `TimeoutStopSec`, and past it the
service manager kills the run in the tick. That kill costs the tick's
reads and the status they would have published, and nothing the run keeps:
the run writes the state directory alone, whose files a `SIGKILL` leaves as
[State directory](#state-directory) states, and the unit then reads
`failed` with the result `timeout`.

The run writes its lines to standard output and standard error in the
loop's thread. A reader that stops draining either stream stalls the loop
until the stream drains or systemd ends the process at `TimeoutStopSec`;
under the unit the streams go to the journal. A stream that refuses a line
stalls nothing: the run drops the line and goes on
([Commands](#commands)). Under the unit both streams are one stream to the
journal service, and a stop of `systemd-journald.service` ends that stream
until the unit's next start, where a restart of the journal service keeps
it (`systemd-journald.service(8)`). From the stream's end the journal
holds no line of the run, a status line, a failed read's line and an
`admitted` line alike, while each tick still publishes its `status.json`
and `status.sealed`, and no alarm row reads the journal. The sign is a `tick`
of `status.json` that rises under one `InvocationID` while the journal's
last line of the unit stays the same line. A restart of the unit gives the
next run a new stream.

### The reports a tick reads

A tick reads the hosts' reports ahead of its instance listing, in one call
of its report source for every host that the directory lists in the zone,
the retired ones among them, in the order of the host numbers
(`ZoneLoop::intake` in
`crates/kestrike/src/failover/zone_loop/observe.rs`, `ReportSource::latest`
in `crates/kestrike/src/failover/zone_loop/sources.rs`). The loop takes
the answers in that order, each at its host's place, and reads a host
behind the end of a shorter answer as `Unreachable`. It checks the bytes
at a place under the report key the directory holds for the host of that
place, so it refuses the report of another host that stands there
([Refused reports](#refused-reports)). An absence or an `Unreachable`
names no host, so nothing shows one that stands at another host's place:
an absence there counts as an answer of a host that gave none, and the
loop can then read that host lost.

The service of this tree holds no source that reads a host's report: its
source answers `Unreachable` for every host
([Status output](#status-output)). What a source owes has no code to hold
it yet. A change that brings a source meets these conditions and states
how it meets each:

- `ReportSource::latest` keeps at most 16 requests in flight (`AT_ONCE` in
  `crates/kestrike/src/storage/store/contract.rs`).
- It holds each request to a deadline of its own, so a host whose request
  fails or reaches its deadline reads `Unreachable` and every other host's
  answer stands.
- It puts each answer at its host's place in the list it was asked for,
  whatever the order in which the requests end.
- It turns the failure of one request, a panic of its own code among
  them, into that host's `Unreachable`: a panic that leaves the call takes
  every host's answer of that tick with it. For a zone that lists no host
  the loop calls it with an empty list.
- It carries the reports of a whole zone on each tick. A report is at most
  93,163 bytes (`MAX_LEN` in `crates/kestrike/src/failover/report.rs`) and
  the directory lists at most 4,096 hosts (`MAX_HOSTS` in
  `crates/kestrike/src/failover/zone_loop/directory.rs`), so the reports
  of one call can hold 382 MB (4,096 x 93,163 bytes), which the loop holds
  in memory until it has read them. The figure counts the reports' bytes
  alone, and nothing that a source or the loop allocates around them.
- Its requests for a whole zone end inside the tick beside the zone's
  store reads ([A tick that runs over](#a-tick-that-runs-over)). 16 is the
  most a source keeps in flight, and the figures here take it as the size
  of each group. At the default `tick_us` of 10 s, with listings that take
  no time, no room for a step and groups that all take the same time, a
  group may take this long; what is bounded is their sum:

  | The zone's store reads | 48 hosts, 3 groups | 4,096 hosts, 256 groups |
  | --- | --- | --- |
  | 1,000 shards at 7 ms a call, 1.33 s | 2.89 s | 33 ms |
  | 4,096 shards at 7 ms a call, 5.38 s | 1.53 s | 18 ms |

  At 7 ms a group the 256 groups of 4,096 hosts take 1.79 s of each tick,
  and the 3 groups of 48 hosts take 21 ms. Each figure follows from the
  survey's formula: the tree holds no measurement of a source.
- No program takes a retired host out of the directory
  ([RB-host-replacement](../runbooks/failover/RB-host-replacement.md)), so
  the count of hosts that a tick asks only rises over a zone's life, up to
  the directory's 4,096.

### A tick that runs over

A tick makes its calls in series: the directory file, the one call of the
report source ([The reports a tick reads](#the-reports-a-tick-reads)), the
instance
listing, the volume listing, then one store read of the census and three
for each shard the directory lists (the shard record, the record of its
active volume and its replacement receipt), so 3,001 store reads for 1,000
shards. The shards' reads go out in store calls of up to 16 reads
(`AT_ONCE` in `crates/kestrike/src/storage/store/contract.rs`). The tick
takes the listed shards 16 at a time, in the order of its reads
([Store reads](#store-reads)), and for one such group it sends the reads
of the shard records in one call, then those of the records of their
active volumes, then those of their replacement receipts: 190 calls for
1,000 shards, one for the census and three for each of 63 groups. A call
sends its reads at once and returns when each has answered or failed, so a
tick holds at most 16 store reads in flight. A tick whose directory the
loop does not admit makes no store
read, and a tick whose census read fails, or returns bytes that do not
decode, reads no shard and no listed disk's record. A shard's reads keep that order, each added
read in the call of its kind, and end at the first that fails: a shard
whose read failed has no read in its group's later calls. A volume record that
the store does not hold fails its read, where an absent receipt reads as
no receipt and the reads go on. A failed read fails its own shard and no
other shard of its call. Each added read has its condition (`shard_records`, `look_up`,
`count_unnamed` and `omitted` in
`crates/kestrike/src/failover/zone_loop/observe.rs`):

- A shard whose record names a spare adds the read of the spare's volume
  record, behind the read of its active volume's record and ahead of the
  receipt's. A group sends the reads of its spares' records in one call
  behind the call of its active volumes' records, for the shards whose
  active volume's record read.
- A shard whose receipt is of a later generation than its record and
  names a created volume that
  is neither its active volume nor its spare adds the read of that
  volume's record. A group sends the reads of
  those volume records in one call behind its receipts.
- A shard whose receipt is of a later generation than its record, names
  as its cause an owner lost in a generation that no session fenced and
  stands under no operator hold adds the read of the shard's coverage
  page 0 (`exit_read`). A loop that holds an operator's release of that
  exit, which the service's loop never holds
  ([Configuration file](#configuration-file)), reads page 0 also for a
  `Shared` shard with no checkpoint, no cut and no ancestry whose active
  volume a receipt of its own generation created and whose owner the tick
  reads lost. A group sends the reads of page 0 in one call behind the
  call of its receipts' volumes. A shard therefore costs six store reads
  at most, and one where the store holds no shard record.
- On a tick where a read shard's active volume has an error run on the
  tick's complete volume listing, or a read
  shard of `Shared` reach holds a receipt of a later generation, the
  lookups add one receipt read for each shard that the loop last read with
  `Shared` reach and an open or issued receipt and that the directory no
  longer lists, and, on a complete volume listing, one record read for
  each listed volume that reads impaired, lost or without a value, that
  no read shard's records name as its active volume, its spare or its
  receipt's created volume, and that no lookup has read retired since a
  complete listing last held it available or left it out. The record
  reads go out 16 to a call, and each
  receipt read is a call of its own. A lookup that fails stops no later one.
- On any other tick whose volume listing, census and shard reads all
  succeeded, the count of unnamed volumes adds one record read for each
  listed volume that reads impaired or lost, that no read shard's records
  name, and that no lookup has read retired since a complete listing
  last held it available or left it out, 16 to a call.
- For `debt_max_us` from a run's first tick, on each tick whose volume
  listing and store reads all answered, the restart read adds one record
  read for each due volume whose record no pass has read retired or
  deleted since a complete listing last left the volume out, 16 to a
  call and ahead of its other reads, one
  receipt read where that record holds the
  one attach event of a volume that has held no tenure
  (`reconcile::unused`) and names a listed shard whose shard record the
  tick read, and at most six reads, once a tick, for each shard the
  directory omits that such a record names
  ([Tick timing](#tick-timing)).
- Each disk that the directory lists under `disks` adds one record read
  to a pass over the list, 16 to a call (`ZoneLoop::sweep` in
  `crates/kestrike/src/failover/zone_loop/disks.rs`). A pass starts on the
  first survey behind a directory snapshot and on a survey that reads an
  active volume of a single-reach shard for the first time or changed. It
  keeps each answer, a record, an absence or bytes that do not decode,
  and reads no disk twice that has one. A survey that reads an active
  volume of a single-reach shard for the first time or changed keeps no
  earlier answer. A read that fails ends the pass's reads of that tick:
  the pass keeps the answers ahead of it, drops the answers behind it in
  the same call and sends no further call, and the next tick reads the
  disks that have no
  answer yet, from the disk behind the failed one
  round the list. The pass ends on the tick on which every listed disk
  has an answer and the tick read the records of each listed
  single-reach shard that an answer names. An answer that shows a volume
  that a flip displaced queues that volume's retirement, and the pass
  reads that record again on its next tick. On each survey on which the
  replacement of a single-reach shard stands at `Open` or `Issued` the
  pass keeps no earlier answer and reads each listed disk's record again,
  to the first read that fails. Where reads fail, such a survey holds the
  answers of one part of the list, from the disk behind the last failed
  read to the next read that fails. At `Issued` the receipt takes the disk that its create
  left on the first survey whose part holds that disk, and until then its
  row reads `Replacing` with the blocker `StoreUnavailable` and that
  disk's host counts no role for the receipt, so the host can take a
  standby role past `host_roles_max`. At `Open` the pick is made among
  the disks of that part, so it can give a disk on the owner's own host
  while a free disk on another host has no answer. So the list adds the
  failed reads of one call to a tick at most, each sent twice where its
  request was lost
  ([Store reads](#store-reads)).

Each listing has
a deadline of 10 s and each store read one of 1 s
(`crates/kestrike-aws/src/config.rs`). Each listing is sent once, and so
is each store read but one whose request is lost, which a tick sends a
second time for up to 16 of its reads ([Store reads](#store-reads)). No deadline
bounds the whole tick. A tick takes the time of its report source's call,
the two listings' time, the count of
its store calls times one call's time, and the seal and publish of its
status: at 7 ms a call, the 190 calls of 1,000 shards take 1.33 s. The
figure assumes a call that takes 7 ms whatever the count of its reads.
This tree holds no measurement
of a deployed store. A zone's own journal gives its mean call time on the
loop's clock for a tick that ran over: the overrun line's store time
divided by its count of calls, `<s>` by `<c>` below. It is the store's
mean call time, for a tick whose every store read answered, which
[Store reads](#store-reads) tells from the journal: in another tick
`<s>`, `<k>` and `<c>` hold the failed sends and the second sends as well. The
tick's `status.json` gives a least count of its reads where
`complete.store` reads true and no row reads `Unobserved`: one read for
the census, one for each row that reads `Initial` and three for each
other row.

A step of the loop acts only within `tick_us` of its survey's time. A step
that the run hands to `ZoneLoop::actuate` `tick_us` or more behind that time
returns `Discard::Overrun` ahead of its first effect (TICK-ORDER in
`crates/kestrike/src/failover/zone_loop/actuate.rs`), and a step that began
in time sends no provider request once the clock reads that bound
(CALL-IN-TICK in the same file). So a zone repairs what a survey and the
step behind it finish inside one tick period, and a zone whose survey alone
takes `tick_us` plans a step on every tick and makes none.

The time of a survey follows from the zone's count of listed shards, the
store's call time `c`, the two listings and the report reads, taken as
groups of 16, the most a source keeps in flight, each of a time `r`:

`survey = ceil(hosts / 16) x r + instances + volumes + (1 + 3 x ceil(shards / 16)) x c`

`hosts` counts every host that the directory lists in the zone, the
retired ones among them
([The reports a tick reads](#the-reports-a-tick-reads)).

The store's part is one call for the census and three for each group of 16
listed shards. The added reads of the list above add their calls on the
ticks that make them: one call for a group whose shards name spares, one
for the volumes that only a receipt of the group
names, one for the group's reads of page 0, and one for each 16 records of
the lookups, the count of unnamed volumes, the restart read and the disk
pass. A lost read adds its second send's call.

The survey has to end under `tick_us` with room for the step's own
requests: a step reads each record again that it writes on, one read a
call, and it begins no provider request at `tick_us` behind the survey's
time or later. The room holds a lost read's second send as well: a call
of second sends can run to a read's deadline of 1 s
([Store reads](#store-reads)), so a survey that would end inside the last
second under `tick_us` ends past it where the store stays silent on that
send. At the default `tick_us` of 10 s, with listings and report reads
that take no time and a survey of three reads a shard, a zone fits a tick
up to these
counts. The directory admits 4,096 shards (`MAX_SLOTS` in
`crates/kestrike/src/failover/standbys.rs`):

| Call time `c` | Largest zone whose survey ends under `tick_us` | Its calls | Its survey |
| --- | --- | --- | --- |
| 5 ms | 4,096 shards | 769 | 3.85 s |
| 7 ms | 4,096 shards | 769 | 5.38 s |
| 10 ms | 4,096 shards | 769 | 7.69 s |
| 20 ms | 2,656 shards | 499 | 9.98 s |

The listings take their time out of the same period: where each takes 1 s,
20 ms a call leaves 8 s, and the largest zone whose survey ends under it
has 2,112 shards, 397 calls and 7.94 s. The step takes its
time out of it too. In the loop's double at 20 ms a call and listings that
take no time, a zone of 2,624 shards, whose survey ends 140 ms under the
period, has the shards of one lost host taken over within 112 ticks, and
one of 2,640 shards, whose survey ends 80 ms under it, has none taken over
in 360 ticks: its steps begin and find no time for their requests. These
two figures and the run of 2,672 shards below come from runs of the double
that no case of the tree makes. The zone of 1,000
shards at 7 ms a call surveys in 1.33 s, 190 calls, and leaves 8.67 s of
the period to its listings and its step. The figures assume a call that
takes `c` whatever the count of its reads; the tree holds no measurement of
a deployed store.

Past that size nothing in the loop stops and nothing is repaired. Each
tick surveys and plans, and its step is discarded; a lost owner's shards
are not taken over, no standby is replaced and no end is written. The
shards' rows keep the states and blockers their records give, so a lost
owner's row reads `Protected` or `Enrolling` with no blocker. `status.json`
reads `overran` true on every tick and the journal holds the overrun line
of each. The zone part counts those ticks as `part.surveys_late`, and the
row `surveys-late` tickets on the status whose count reads above 2 ([a late status](../runbooks/failover/RB-control-plane.md#a-late-status)). `shard-unserved` pages
once a shard has stood unserved for its bound and names no cause. The service of this tree surveys and actuates
nothing, so on it a long survey changes what a status shows and no repair.

The zone's own call time is the overrun line's store time divided by its
count of calls, `<s>` by `<c>` of the line
`tick <n> took <d> us, longer than tick_us (<t> us)` below, and `<i>` and
`<v>` of the same line are the two listings' times. A zone whose ticks end
inside `tick_us` prints no such line: `ended_us - observed_us` of its
`status.json` is the tick's whole time, the listings included, and that
time divided by the calls of its survey bounds the call time from above.

The run prints four lines on standard error about a tick's timing. Each
stands apart from the `status_schema=<n>` line, which a run prints once, on
standard output, ahead of its first status line.

- `tick <n> took <d> us, longer than tick_us (<t> us)`: the tick ran over.
  Its `status.json` reads `overran` true and `ended_us - observed_us` reads
  `<d>`. The tick's listings and store reads count as they stand: an
  overrun voids no evidence. Behind those words the line holds the time of
  each source's reads on the loop's clock,
  `: instances <i> us, volumes <v> us, store <s> us in <k> reads, watermark <w> us in <n> raises`,
  and it ends with `, store calls: <c>`. A
  call's time runs from the run's clock reading ahead of it to the reading
  behind it, so `<i>` holds the reads of the directory file and of the
  hosts' reports, which stand between the tick's start and the instance
  listing, and `<s>` sums the tick's `<c>` store calls, which sent `<k>`
  reads, answered or
  failed. A read that the tick sent a second time counts twice in `<k>`,
  once for each send, and a call of second sends counts in `<c>`. `<w>`
  sums the tick's `<n>` watermark writes: the
  store client raises the marks of one call's reads in one write behind
  that call, and the
  run reads its clock behind that write and its sync in the state directory,
  so a disk under the state directory that answers late shows in `<w>` and
  `<s>` holds the calls alone. A tick makes one such write for each call
  that read a shard record that changed, and the first tick behind `init`
  one for each call of shard records. The four hold the tick's reads and
  its watermark writes and
  leave out its seal, so `<d>` is their sum or more. No decision of the loop
  reads them.
  Where the tick sent store reads a second time
  ([Store reads](#store-reads)), the line holds `, second sends: <r>`,
  their count in the tick, ahead of `, store calls: <c>`; a tick that sent
  none prints the line without those words.
- `tick <n> published and printed its status for <p> us, longer than tick_us (<t> us)`:
  the publish of the tick's status files and the print of its lines, which
  follow the reading `ended_us`, took `<p>`. That time counts as the tick's
  own as well.
- `tick <n> made no progress for <s> us, longer than two reads' deadlines and one tick period (<b> us), so its listings count from its start`:
  two of the tick's marks of progress stood `<s>` apart, and the run
  reports no end for the tick. Where a reading of the loop's clock failed
  at one of those marks, the run prints
  `tick <n>: a reading of the boot clock failed at a mark of the tick's progress (<error>), so its listings count from its start`
  in this line's place, with the error of the first failed reading, and
  reports no end for that tick either.
- `tick started <n> us after the previous one, more than 2 tick periods (<g> us)`,
  then the words on a previous tick that ran over and on the restart: the
  tick started outside the listing gap of the one before. `<n>` counts from
  the previous tick's start or, behind a tick that ran over, from one tick
  period before the end the run reported for it; a tick that printed the
  line on no progress counts from its start. Every print of the line
  carries the same clause,
  `where a previous tick that ran over counts from one tick period before its end`.
  Behind a tick that printed the line on no progress the clause gives no
  count of that print: the run reported no end for that tick, and `<n>` is
  the time from that tick's start to this tick's start, the standstill
  included. The zone's
  dwells, absence counts and error runs start again from this tick's
  listings, and every host's answered window restarts.

One tick can print all four lines. It prints the gap line at its start,
ahead of its reads. It prints the other three behind its publish and its
status line, in this order: the overrun line, the line on a slow publish,
then the line on no progress or the line on a failed reading of the clock.
A tick that prints the line on no progress prints the overrun line or the
line on a slow publish as well, since the time it stood still falls ahead
of the reading `ended_us` or behind it. The three lines carry the tick's
number, which the tick's status line prints as `tick=<n>` and its
`status.json` as `tick`. A line and a document are of one tick where both
are of one run and those numbers are equal. The gap line carries no
number: its tick is the one whose status line the run prints next behind
it.

The listing gap is LISTING-FRESH (`gap_origin` in
`crates/kestrike/src/failover/zone_loop/evidence.rs`). A complete listing
continues the dwells and runs of the previous complete listing when it is
read at most `LISTING_GAP_TICKS` (2) tick periods behind that listing or,
behind a tick that ran over, at most one tick period behind that tick's
end, and at or after that end. The run reports each tick's end to the loop
(`ZoneLoop::ended`) with the identity of the observation it ends, and the
loop files it under its own number of the
tick it last observed. The end is the reading the run takes behind
the tick's publish, the print of its lines and the line on a slow publish,
ahead of its wait. An end that carries the identity of an earlier
observation, that of a survey which a repeat inside half a tick period
followed among them, changes nothing, an end for another tick than the last
complete listing's changes nothing, and a second end for one listing changes
nothing, for the listings and for the spacing of the hosts' reports alike.
A second complete listing of one numbered tick takes the first
end reported behind it.
A tick's own length therefore leaves
its listing inside the gap. A zone whose every tick runs over prints the
overrun line on every tick and the gap line on none, and its loss evidence
grows from tick to tick. A loop that stood still between two ticks prints
the gap line: for more
than one tick period behind a tick that ran over, or so that two tick
starts stand more than two tick periods apart behind one that did not. A
failed listing and one that names a row in two forms restart the dwells and
runs at once, whatever the times.

The run tells a tick that worked from one that stood still by the tick's
marks of progress. It reads the loop's clock behind each store call and
each listing, answered or failed, behind each watermark write, behind the
publish and behind the print
of the tick's lines, and keeps the longest time between two readings of
the tick. A tick whose longest time is at most two listings' deadlines
(20 s) and one tick period reports its end: 190 calls of 7 ms do, a
read that fails at its deadline does, and at a `tick_us` of 1 ms so does
a listing that ends 10 ms or 20 ms behind its deadline. A tick whose longest time is above
that bound prints the line on no progress and reports no end, as a host that
suspends or a process that is stopped for an hour between two reads
gives. Its listing then keeps the bound of two tick periods from the
tick's start: at a `tick_us` of 20 s or less the next listing restarts the
dwells and runs and the next tick prints the gap line, and at a longer
`tick_us` it does where it is read more than two tick periods behind that
start. A listing that answers behind such a standstill is late
(`InstanceSource::late`, `VolumeSource::late`): the run holds the longest
time up to the listing's answer ahead of the loop's judgment, and the
dwells or runs of that listing start anew at it, so it joins no listing
before the standstill. The loop records a listing at its tick's start, which
lies ahead of the standstill, so the listing behind a late instance listing
adds no time to a dwell, and a dwell grows again from that listing on. For the run of error views that the
evidence of a lost `Attached` tenure needs, a late listing of volumes counts no view
(`VolumeMemory::late`), so that run starts at the next listing that comes in time. A listing that answers 9.9 s behind its request
continues them. A standstill at or under the bound reads as the tick's own time: a
dwell gains at most two tick periods across such a tick and a count one
listing.

The run judges a listing late at the listing's own answer and at no later
mark. A standstill above the bound that falls behind both listings,
between two store reads or between the last read and the end of the
publish, therefore changes no judgment of its tick: the tick publishes
its rows and its sealed status, made from the listings read ahead of the
standstill, under the `observed_us` and the `observed_at_us` of the tick's
start. Where the standstill ends ahead of the reading `ended_us`, which
the run takes behind the survey and the seal, `ended_us - observed_us`
holds it and the document reads `overran` true. Where it falls in the
publish, `ended_us` stands ahead of it and the line on a slow publish
names it. In both cases the run prints the line on no progress behind the
publish, with the tick's number, and reports no end for the tick. A
reader of such a status finds that line in the journal: the status's rows
stand on listings older than the standstill, and the next listing is held
to the bound from the tick's start, as the paragraph above states.

The answered window of the hosts' report reads keeps the bound it had: a
tick that starts more than two tick periods after the start of the one
before restarts it for every host. Under ticks longer than two tick periods
it restarts on every tick with no gap line, and a host then reads lost by
its directory retirement alone.

The gap between two advances of a host's reports dates a standby's
nomination for the takeover fence (REPORT-GAP in
`crates/kestrike/src/failover/zone_loop/evidence.rs`, `nominated` in
`crates/kestrike/src/failover/zone_loop/plan.rs`). The gap runs from the
host's previous advance, or from its baseline before the first one. A call
marks every host's read unanswered, which leaves each host's next advance
with no measured gap, where the call starts more than two tick periods
behind the origin a listing counts from: the start of the call before it or,
behind a tick that ran over, one tick period before the end the run reported
for that tick's survey. Behind a tick that ran over and reported its end, a
tick that starts at most one tick period behind that end therefore keeps
each gap measured. The loop then admits a gap of at most one report period,
one tick period and the time that tick ran past its period, and counts the
part of the gap above one report period and one tick period as age of the
nomination. That age, with the attempt's age at its seal, the time the loop
has held the report and the time from the survey to the end's last reading
of the clock ahead of its write, stays within the silent window (`silent=`
of the run's first line, 60 s at a report period of 10 s).

The silent window also has to exceed the longest age that a standing refusal
can have when the loop acts on it: two detector windows of the zone's agents,
the longest local record read of a standby, the time from the sample of the
standby's last status to the seal, up to twice `STALE_US` (6 s) and one turn
of the agent, the part of the report gap above one report period and one tick
period, and the time from the survey to the end's last reading of the clock,
less than one tick period. This is a condition of liveness and makes no end
safer. Where it fails, every refusal can be too old when the loop acts on it,
so a lost owner is never fenced. `fence-overdue` does not show it where the
age at the seal, with the time the loop has held the report, is past the
silent window at the survey. Where only the gap's part or the time to the end
takes the age past, the loop counts the wait and the row fires at its bound.
The service cannot read the agents' detector window and checks nothing here:
an operator compares the two in [step 4 of
RB-activation](../runbooks/failover/RB-activation.md#step-4-the-service-has-a-report-source).

The standby's agent says at the seal whether the nomination still stands
(`Agent::seal` in `crates/kestrike/src/host/agent.rs`). It keeps the age of
a refused takeover only while its failure detector stands behind a
nomination of that shard at that `(g, owner, E)`, and the loop ends no owner
on a refusal with no age. The reading (`Watch::stands` in
`crates/kestrike/src/failover/detect/host.rs`) asks what a new witness asks,
with one difference: where the quorum of the probers has lapsed, the
nomination stands while the probe cycle that reached the quorum holds, the
host does not suspect itself, its
clock is trusted, each vote that still counts confirms the agent's own
suspicion of the owner (a vote that reads declared confirms no silent
suspicion), neither that suspicion nor such a vote needs a second observer
class, and the owner is not heard (`Watch::heard_within_return`). The owner is
heard while its newest heartbeat reads healthy and fewer than two empty
detector windows stand behind it, or as many as a heartbeat's delivery bound
spans, whatever its progress. The reading mints no witness and starts no
takeover. A vote that reads the owner alive, a detector window that reads it
alive and an unobserved window each end the cycle, and the owner's heartbeats
turn the suspicion gray, which one observer class does not nominate on.

An owner that is heard again ends the reading, and a new witness is refused
with it, by a rule that `Watch::nomination` asks ahead of the count of votes.
From the first healthy heartbeat that the agent's detector admits under a
silent suspicion, the detector declines the nomination for `dwell` plus
`exit_windows` windows of its `DetectBounds`, while the owner is heard by that
same function. The owner keeps its attach on every report sealed in that time.
Past that span a silent suspicion that still stands nominates again:
heartbeats that arrive in every other window hold it silent, since its exit
needs `exit_windows` windows in a row. A standing quorum then ends the owner,
heard or not. Under a lapsed quorum the owner keeps its attach on every report
sealed while it is heard. Once it falls silent, the reading comes back at the
close of the second empty window behind its last heartbeat, or of as many as
the delivery bound spans.

Two limits stay. An owner that is heard again behind the seal, or so shortly
ahead of it that the reading still stands, is ended on that report. A
standby that hears neither the owner nor a prober, while too few hosts are
suspected for its agent to suspect itself, keeps the age until the attempt
passes the silent window.

The silent window bounds the age that the loop counts. The attempt's real age
at the end's last reading of the clock can exceed it by up to one report
period and one tick period, while each read of the report source returns the
newest sealed report. A pause of the agent between the clock reading that it
hands to `Agent::turn` and the delivery of that turn's report adds its length
to the real age and is in no term: the seal dates the attempt by that
reading. A caller of `Agent::turn` hands over in that reading the time at
which each datagram of the turn came: the turn gives it to the detector as
the receipt time of every heartbeat (`Agent::admit`), so a datagram that
waited for its turn counts as received at the reading, later than it came,
and that reading dates the evidence that its sender was heard
(`Watch::admit`). The end's last reads and its write follow the end's
reading and are
not counted, so neither figure is a deadline for the write.

Behind the owner's ended entry the end of another displaced host needs the
standby's refusal alone, with an age or without one, in a report that names
its host the standby and whose gap the loop measured. One host is excepted:
the host that the census names in the standby's stead keeps its attach on
every survey whose whole listing of the volume omits the standby's instance,
and on a survey that reads the owner's host `Live` and holds no refusal of
the standby with an age inside the silent window (`fence_ends` in
`crates/kestrike/src/failover/zone_loop/plan.rs`). An agent of a build
that seals the age always leaves that bound alone on an owner's end: an owner
that is heard again can then be ended until the counted age passes the silent
window.

An End, a mark or a gone write whose reply never came can still commit. The
loop writes that volume's record back unchanged ahead of the steps of its
next actuation, and again until one write-back commits or finds the record
moved, so the write in flight loses its condition (`ZoneLoop::settle_marks`
in `crates/kestrike/src/failover/zone_loop/reclaim.rs`). A new run does this
once for the last write that an ended run left in a takeover fence. It notes
that debt at the shard's own first read of the shard record and of the
active volume's record, for a shard the directory lists
(`ZoneLoop::owe_mark`). A lookup that reads a volume's record for the count
of impaired volumes notes no debt, and a new run owes none beside an owner
whose attach is live.

The write that completes a takeover fence waits `detach_settle_us` from the
first survey behind the last listing that showed a host marked by then
(LAST-MARK in the same file). A listing of a discarded survey counts as
well, and so does one read before the loop knew of the mark.
A gone write on a volume whose record names another shard than the one that
asks waits so too, whoever owns the asking shard: the fence that it can
complete is the named shard's.

At ticks of 21.007 s the gap adds 1.007 s to the nomination's age. A gap of
at most one report period and one tick period adds nothing. The loop reads
the gap's length, the overrun and whether each read answered, and no cause
of a late report: a gap above that bound nominates nothing, as where a read
between two advances showed the earlier report across a tick that ran over,
and a late report whose gap fits the bound nominates with its excess
counted. The dating rests on a premise that the loop does not check: a read
of the report source returns the newest report its host has sealed. A read
that finds no report behind one that was read, and a report that fails its
check, leave the held report's gap unmeasured until the host's next advance,
and they change no other reading of the host. A gap is also unmeasured
behind a tick over two tick periods that reported no end, or reported it
under another survey's number or behind the next tick's start, as a tick
that stood still or a run that ended inside its tick gives, behind a failed
read, a refused duplicate and a tick whose directory was unread or refused,
and at a host's first report, the first report of a new boot of its agent
and the first report a new run reads. A zone whose ticks start more than
`silent_us + report_period_us + tick_us` apart, 80 s at a report period of
10 s and the default `tick_us`, reads no nomination and so starts no
takeover fence. The spacing of two tick starts is the difference of
`observed_us` in two documents of one run whose `tick` numbers differ by
one: the service replaces `status.json` at each tick, so two documents
that a collector holds can stand several ticks apart, and their
difference then spans as many starts. An overrun line,
`tick <n> took <d> us, longer than tick_us (<t> us)`, whose `<d>` is above
that sum on every tick shows this state ([a late
status](../runbooks/failover/RB-control-plane.md#a-late-status)). A shorter
`<d>`, or no such line, does not rule it out: `<d>` leaves out the publish,
the print and the wait for the next start. The state's alarm is the row
`status-late`, and the status takes no field for it. Each tick publishes
one status at or after its start and before the next tick starts, so two
consecutive spacings of publishes together are longer than one spacing of
tick starts: while a zone's ticks start more than that sum apart, the
publishes of each three consecutive statuses span more than the sum. The
row reads accept times on the evaluator's clock, and that span, less the
fall of the collection delay from the first of the three statuses to the
third, is the sum of their two accept spacings. So `status-late` fires on
at least one of each two consecutive statuses under two conditions. The
zone's window is at most half the sum: the shipped 20 s for a zone whose
`tick_us` is at most 10 s and whose sum is at least 40 s, 80 s at the
defaults, and twice the zone's `tick_us` for every other zone, as
the entry of the row below deploys it, which is at most half the sum in
every configuration that validates, whose sum is at least five tick
periods. And the collection delay falls, from one status to the second
behind it, by no more than the sum less twice the window: 40 s at the
defaults, and at least one tick period under a window of twice `tick_us`.
Past that fall the row can stay quiet through the state: statuses that
ticks of 1 s at a report period of 4 s, whose sum is 29 s, publish 30 s
apart, at 0 s, 30 s and 60 s, and that a backlog delivers at 60 s, 62 s
and 64 s, fire no window of 2 s.
Neither the loop nor the evaluator holds the delivery to that bound. The
row also fires far below
that spacing, so its firing shows a late status, and the difference of
`observed_us` in two documents whose `tick` numbers differ by one, held
against the sum, shows the state.
The shard's row reads `Protected`. Where the loop acts and the
standby's nomination stands, the End it awaits alarms `Fence` once it has
waited `ZoneBounds::fence_us`, and `fence-overdue` fires. A loop that acts meets an earlier limit:
TICK-ORDER refuses an actuation one tick period or more behind its survey's
time, so a survey whose own reads take that long plans a step and acts on
none.

The silent standby's rule (SILENT-STANDBY in
`crates/kestrike/src/failover/zone_loop/silent.rs`) keeps a run of
surveys, and a survey more than the fresh window, `fresh=` of the run's
first line and 30 s at a report period of 10 s, behind the run's latest
starts a new run. Under ticks that start more than the fresh window
apart the loop therefore reads no named standby silent: a standby whose
host reports while its waiting process is gone keeps its designation,
and a shard with no other fault reads `Protected` and takes no
successor for it.

The same run reads a named standby whose host sends no report beside a
healthy instance (QUIET-HOST in
`crates/kestrike/src/failover/zone_loop/silent.rs`). Such a host reads
`Unknown` and never `Lost`. Beside an owner that reads live with its live
attach of the active volume, and with the instance of the standby's host
listed `running` with both status checks `ok`, the standby reads silent
once the loop's own clock stands more than `standby_silent_us`, 93 s at a
report period of 10 s, behind the latest of three times: the run's first
survey, the first survey that read the report source whole beside that
host since the last that did not, and the last read of that host's report
that returned a report the loop recorded, went unanswered or was refused.
The plan then reserves another host as it does for a standby with no wait
entry. While the standby still reads unknown, each later step of the
reserved host, to its designation, is planned only on a survey that reads
the standby silent in this way
(`displaced` in `crates/kestrike/src/failover/zone_loop/plan.rs`), so a
doubt of the report source behind the reservation pauses them until the
bound has passed again; a standby that reads live again is displaced by
the older rule, which asks no such proof. The census entry stays. Each
survey of the pause decides two things for the slot from what it reads
itself: on a survey that reads the record the slot holds no unit of
`enroll_inflight_max`, also where its host holds an enrolled pair, and on
every survey of the pause, one that reads no directory or leaves the
shard's record unread among them, the clock of a slot whose host holds no
enrolled pair and the clocks of that host's attach request stand. The
pause stands on each survey that keeps the run
of the silence short of its proof, and a survey that reads the owner other
than live beside a whole instance listing ends that run and the pause with
it. Two readings take a slot out of the pause for the survey that makes
them: its host reads lost, or the directory lists it draining or retired,
and the older road below goes on, as the plan reads it on that survey. One older road takes the
role of a standby that reads unknown with no such proof: the attach bound
of a named standby whose instance a whole listing of the active volume
omits (LISTED-STANDBY in the same file). The report source
reads whole beside a host on a survey that read the directory, whose every
report read returned a report the loop accepted, the host's last accepted
bytes again, or no report for a host of which the loop holds none, and on
which every other host of the zone holds a fresh report or reads lost
beside a read instance listing (REPORTS-WHOLE, `Reports` in
`crates/kestrike/src/failover/zone_loop/observe.rs`). A host that the
directory lists `retired` stands outside the refused, the missing and the
unheard of this reading by that state alone. A read of its report that
goes unanswered still puts the source in doubt, and the loop counts the
first reply of bytes older than the report it holds of a host as such a
read, a retired host's among them. One unanswered read,
one refused reply, a read that returns no report for a host whose report
the loop holds, a second silent host and a new run each start the bound
anew, and the shard's row reads `StandbyUnknown` with `LossUnconfirmed`
meanwhile. Two hosts silent at once therefore move nothing: each shard
that names one of them standby keeps that row, and `status.json` reads
`verdicts.unknown` at 2 or above beside a `complete` that lists `reports`.
A report source that answers a host's old bytes while the host publishes
new ones reads as a stopped publisher. Under the service's own report
source, which answers `Unreachable` for every host, no owner reads live
and the rule never stands.

A dwell of an instance (`stopped_dwell_us`, `impaired_dwell_us`) grows by
the time between two such listings, at most two tick periods a pair. Under ticks
longer than two periods a dwell therefore takes longer than its configured
time: a stopped dwell of 300 s at the default `tick_us` spans 15 pairs of
listings, 315 s of ticks of 21 s. A count (`absent_ticks`, `loss_ticks`)
takes one listing a tick, so it takes its number of ticks at any length.
A listing's time on the loop's clock is its tick's start, whenever inside
the tick the listing answered. A dwell can therefore read longer than the
state stood, by at most the time the listing that began it took to answer,
two listings' deadlines and one tick period at the most.

`stopped_dwell_us` sets a second time as well: how long the parked entry of a
single-reach shard's owner on another or a blank device has to stand, under a
committed label, before it counts as evidence that the tenure is lost
(`ZoneLoop::evidence` in `crates/kestrike/src/failover/zone_loop/plan.rs`).
That time is the loop's own clock since the first survey that read the entry
at the attempt. A report of the owner without the entry, a raised attempt and
a new loop start it again, and it reads no listing. A person who undoes a
wrong bind has the whole of it. Keep it above that owner's serving window,
which a single-reach owner starts with at 10 s at the most (`WINDOW_MAX_US`
in `crates/kestrike/src/failover/single_reach.rs`), by more than the two
clocks' rates differ over it: the evidence then stands more than one window
behind that first survey, and the 20 s that the new generation's owner waits
(`GENERATION_WAIT_US`) follow it. The service refuses a dwell of zero and
compares it with no window. Under a pending label or none the loop asks no
dwell: the evidence stands at the first survey that reads the owner's host
live, and the new owner's wait alone holds the displaced owner's last window
apart from its successor, at any dwell.

The loop seals one status a tick, so ticks that run over stretch every
alarm window that counts statuses: a window of six reports
(`store-unread`, `sources-unread`, `instances-unread`) spans 126 s of
ticks of 21 s where it spans 60 s of ticks of 10 s. The catalog's `basis`
marks those windows `assumed`, and no measurement of this tree sets them.
Two rows of `crates/kestrike/src/failover/report/alarms.json` count time
on the evaluator's receive clock and read a zone's status itself:

- `status-late` fires on the first status, or the first evaluation
  instant, more than 20 s behind the zone's last accepted status. The row
  reads `zones.tick`, the number of the tick whose survey the sealed
  status holds: the run seals a tick's status behind its survey and ahead
  of its publish, and `status.json` of the same publish carries that
  number as `tick` and, from format 5 on, as `part.tick`
  (`jq .part.tick`), beside that tick's `overran`. The status that ends a
  silence therefore names the tick that ran over, where one did. 20 s is
  `LISTING_GAP_TICKS` times the default `tick_us` of 10 s, and the row
  assumes that default. The row reads the spacing of accepted statuses on
  the evaluator's clock and no tick length. On that clock the spacing of
  two statuses is the time between their two publishes, plus the later
  status's collection delay, less the earlier one's. A tick longer than
  two tick periods opens such a spacing wherever the later status's delay
  is no shorter than the earlier one's. A shorter overrun opens one behind a
  short tick: ticks of 1 s and then 12 s that start 10 s apart publish
  21 s apart. A stopped service and a late delivery open one with no
  overrun. While a zone's ticks stay longer than the window the row fires
  on each status: read the repeats as one condition under the escalation
  that is open. The sealed status carries no tick period, so the catalog has no
  form that takes the zone's own. For a zone whose `tick_us` is above
  10 s, deploy the evaluator with this row's window raised to twice that
  `tick_us`: under the shipped window a zone whose `tick_us` is above 20 s
  reads late on every status of a healthy loop. For a zone whose
  `silent_us + report_period_us + tick_us` is below 40 s, twice the
  shipped window, deploy the evaluator with this row's window lowered to
  twice that zone's `tick_us`: the row is the alarm of a zone whose ticks
  start more than that sum apart, which reads no nomination. It fires on
  at least one of each two consecutive statuses of such a zone where its
  window is at most half the sum and the collection delay falls, from
  one status to the second behind it, by no more than the sum less twice
  the window, as the paragraph above on a zone that reads no nomination
  states.
- `status-absent` fires after 60 s. Each of the two rows fires at the
  evaluator's first evaluation past its own window, so at the shipped
  windows one long silence passes the window of `status-late` 40 s ahead
  of that of `status-absent`, and an evaluation that comes more than
  60 s behind the last accepted status fires both.
  On an evaluator deployed with the window of `status-late` raised to
  twice a zone's `tick_us`, as the entry above states, `status-late`
  fires at twice that `tick_us` and `status-absent` at its own 60 s, both
  counted from the zone's last accepted status. `status-late` then fires
  first only for a `tick_us` under 30 s, ahead by 60 s less twice the
  `tick_us`; for a `tick_us` of 30 s or more `status-absent` fires with it
  or ahead of it, unless that row's window is raised as
  [Status output](#status-output) states. Both route to
  [RB-control-plane](../runbooks/failover/RB-control-plane.md#a-late-status),
  whose section on a late status is read first. A tick that takes longer
  than 60 s fires both on a unit that runs. `status-absent` shows a receive
  gap above 60 s and no cause: compare the overrun line's `<d>` with the gap
  before naming the tick.

Neither row reads `zones.flags.store`. A slow store that answers every
read raises no store alarm, and the late status is then the one signal of
it. Where a store fault raises a row of its own as well, the two tickets
stand side by side. One overrun of an active unit is by itself no ground
for a stop, a start or a repair of the service. A run of them is a ground
for the escalation of
[RB-control-plane](../runbooks/failover/RB-control-plane.md#a-late-status):
a step of the loop acts only within `tick_us` of its survey's time
(TICK-ORDER in `crates/kestrike/src/failover/zone_loop/actuate.rs`), so
while each tick's survey takes `tick_us` or longer every step is discarded
and the zone repairs nothing. The zone part counts that state as
`part.surveys_late`, the ticks in a row that made no step (LATE-RUN in the
same file). The loop reads the time its sources spent behind each survey
(`VolumeSource::spent_us`) and counts the tick where that is `tick_us` or
more, the reading at which `ZoneLoop::admits` refuses a step. A loop that
actuates also counts a tick whose actuation it refuses `Discard::Overrun`,
once, and the next part carries that tick. A survey that ends inside
`tick_us`, or whose sources state no time, ends the run, unless the loop
refused the actuation of the tick before it: a loop whose surveys end just
inside `tick_us` and whose acts then all come too late counts each tick.
An actuation that the loop admits ends the run, and a new run starts at
zero. The count rises on a tick whose plan holds no step as well.
`overran` is true where one whole tick, its seal included, took more than
`tick_us`, while `part.surveys_late` counts ticks in a row by the survey's
time and by the refused act, so a tick that its seal alone carries past
`tick_us` reads `overran` and counts nothing. The part is the reading of
the run, and the journal's overrun line says which source took the time:
a tick prints that line only where its whole time passed `tick_us`, so a
slow seal prints it behind a survey in time, and a survey of exactly
`tick_us` counts where the tick may print none. The row `surveys-late`
reads the count itself and tickets on the status whose count reads above
2, and routes to the same section: it joins no late ticks that stand
apart and no count of an earlier run, and one late survey, or two in a
row, raise nothing. A run of exactly three late surveys may show its 3
for one survey only, since the tick behind a late tick starts with no
wait; the ticket ends on the first survey in time and fires again three
late surveys later, and a ticket that returns under one standing cause
is one condition. A zone whose surveys run late, late and in time
without end reads 1, 2 and 0 and raises no `surveys-late`: it acts on
each third tick, and `status-late` can fire there on each late survey
that follows one in time, where the two publishes stand more than its
window apart. The rows that the missing steps leave behind them fire
later, `enrolling-past-stuck-bound` and `shard-unserved` among them: in
the loop's double a zone of 2,672 shards on 167 hosts at 20 ms a store
call, whose every survey outlasts its tick, raises `surveys-late` at tick
4, `no-standby-past-target` at tick 61, `enrolling-past-stuck-bound` at
tick 96 and `shard-unserved` at tick 111 behind the loss of one host. That
double counts by its refused actuations, so its row fires one tick behind
a run that reads its sources' time.

### Store reads

[A tick that runs over](#a-tick-that-runs-over) counts a tick's store
reads, 3,001 for 1,000 shards. It counts the calls that send them as
well, 190 for those shards. Every
read is one strongly
consistent `GetItem` with a deadline of 1 s
(`crates/kestrike-aws/src/config.rs`), sent once, or twice where its first
request is lost.

A read whose request is lost is sent once more, ahead of the tick's next
call and in one call with the other lost reads of the call that sent it,
and the tick takes the second send's answer. A request
is lost where the call ended before its first request byte (`Unsent`) or
ended at its deadline, in transport, or with a 5xx or another reply the
client cannot use (`Transport`): the tick holds no answer of the store that it can use
(`ReadFailure::Lost` in `crates/kestrike/src/storage/store/contract.rs`,
`Dynamo::read_cause` and `Dynamo::read_all_cause` in
`crates/kestrike/src/storage/store/dynamo.rs`). A
4xx reply with an error code is the store's answer and is sent once: a
throttled read (`ThrottlingException`,
`ProvisionedThroughputExceededException`), a denied one and every other
code. A record that does not decode, one of a format the build does not
read and an absent record are answers as well. The store client sends no
call again by itself, so every second send is the loop's.

A tick makes at most 16 second sends (`RESENDS_A_TICK` in
`crates/kestrike/src/failover/zone_loop/observe.rs`), over all its store
reads, the restart read and the lookups among them. Behind the sixteenth,
a lost read fails at its first send: a call that loses more reads than
the tick has second sends left sends its first lost reads again, in the
order of the call. The count bounds what the loop adds
to a store that fails widely: 16 requests a tick, 0.5 % of the 3,001 reads
of 1,000 shards. Their time has a bound of its own. The loop tests the sum
of that time ahead of each call of second sends, in every call of the
tick: the
census, the shards' records, the lookups, the count of unnamed volumes,
the restart read and the disk sweep. A call of second sends that the store
answers adds
its own time to the sum, the run's clock read ahead of that call and
behind it, and nothing of the call that lost them, so a call that ran to
a read's
deadline takes no second send from a later read. A call of second sends
in which a read is lost again adds the time of both calls. A lost read that
finds the sum at half of `tick_us` or more fails at its first send
(`Resends` in `crates/kestrike/src/storage/store/client.rs`,
`ZoneLoop::resending` in
`crates/kestrike/src/failover/zone_loop/observe.rs`). The run's clock is
read at each call's start and at its end, so a standstill of the loop
ahead of a call adds nothing to the sum. The count and
the sum are the second sends' two bounds at every time of their tick: a
read lost in the last second ahead of `tick_us`, or past it, is sent again
as any other.
One record takes a third bound. A record whose read ended lost in the tick
before, at a second send or behind a second send that this bound held
back, is sent again only where a call of second sends as long as the call
that lost it ends ahead of `tick_us`, counted from the tick's start, or
where that call ended past `tick_us` already. The call of second sends
passes over a record that the bound holds back and sends the other lost
reads again. A record that stays unreadable so carries
one tick past its period by its second send and no later one: each later
tick ends without that send, the record's shard unread, and the record
takes both sends again once a read of it is answered (`Relost` in
`crates/kestrike/src/storage/store/client.rs`).
Where one read of each call
runs to its deadline of 1 s at both sends, a tick of 10 s makes three
second sends, since the third such read brings the sum to 6 s, where the
count alone allowed 16 s. Where six calls each lose one first send at that
deadline and each second send answers at once, the tick makes six second
sends and the sum stays at 0 s. An answered read and a listing leave the
sum as it is, so a tick whose first sends alone
run long still runs over, and a run that gives no reading of its clock is
bound by the count alone.
The second sends run inside the tick: its duration, its overrun line and
its marks of progress hold them, and an overrun line names their count
ahead of its count of store calls
([A tick that runs over](#a-tick-that-runs-over)). Each failed send
is one failed read of the tick's `store:` line
([Failed reads](#failed-reads)) and of the sealed status's
`zones.store.outcomes.unavailable`, also where the second send answered.
A 5xx reply, such as `InternalServerError` or `ServiceUnavailable`, reaches
the loop as `Transport` and is sent again: the count holds what the loop
adds behind such replies to 16 reads a tick.

A tick reads its shards once round the directory's list, 16 at a time.
It asks every
listed shard, and each shard whose read fails has its own failed read: a
store that is slow alone makes the tick run over
([A tick that runs over](#a-tick-that-runs-over)) and leaves no shard
unread. Where the tick before it left a shard unread, a tick starts at the
first such shard behind that tick's own start, in the order of that tick's
reads, while the directory still lists the shard: the tick before it read
every shard between the two starts. So a store that answers the reads of
`k` of `n` listed shards a tick and refuses the reads behind them has
every shard read within `n / k` ticks, rounded up, 2 ticks for 800 of
1,000. Such a store completes the groups whose reads it answered whole
and, of the group at which its answers end, the shards whose last read
it answered: that group's shard records and volume records are asked
ahead of its receipts. The counts follow the group's shape. A full group
whose shards name no spare takes 48 reads, 49 with the census for the
first group, and its first shard is read by the tick's 34th answered
read: the census, 16 shard records, 16 volume records and one receipt.
Where all sixteen shards name a spare the group takes 64 reads and its
first shard is read by the 50th, and in a zone of `n` shards below 16
with no spare the first shard is read by read `2n + 2`, the 12th for
five shards. A receipt's volume and a read of page 0 that the first
shard needs stand behind the group's receipts and add to its count. A
store that answers fewer reads of a tick than its first shard needs
leaves every shard unread on every tick: each row reads `Unobserved`
with source `Store` and a rising `ticks`, `complete.store` reads false,
the tick's `store:` line counts the refused reads, and `store-unread`
fires on the sixth such status. A loop of one read a call read ten
shards a tick from a store that answers 33 reads of a tick, and went
round a zone of 100 shards in ten ticks; in groups of 16 the same store
has no shard read. The group's size does not follow the store's answers,
so the way out is the table's read capacity, which this section states
below. A shard whose reads fail at every tick is taken as the start only
from a tick that started at another shard, and the tick that starts at it
takes its next start from the shards behind it. Behind a tick that read
each shard behind its start, and in a new run, which keeps no start, a
tick starts by its number: the first tick of a run
starts at the list's first shard, the second at its second, and a tick
whose start passes the list's end starts at the first shard again
(READ-ROTATION in `crates/kestrike/src/failover/zone_loop/observe.rs`).
The run keeps the start as the shard's ID, in memory alone.
The document's rows stay in the directory's order.

What a failed read, one the store refuses with an error code or leaves
unanswered at its one send or at
both, changes in the
tick's status goes by the read (`ZoneLoop::observe` in
`crates/kestrike/src/failover/zone_loop/observe.rs`):

- The census read: every shard of the zone reads `Unobserved` with source
  `Store` on that tick, and `complete.store` reads false.
- A read of a listed shard's records: the shard reads `Unobserved` with
  source `Store` on that tick, and `complete.store` reads false. The shard
  has no read in its group's later calls, the other shards of the group
  keep theirs, and the next tick reads the shard
  again.
- A lookup, or a read of the count of unnamed volumes: `complete.store`
  reads false, and each shard's row stands as the shard's own reads left
  it, but for its loss reading: a failed lookup leaves the membership of
  the listed volumes unknown for every shard the tick read
  (`Lookup::unknown` in
  `crates/kestrike/src/failover/zone_loop/observe.rs`), so each shard's
  run of complete ticks starts again and a lost volume's shard reads
  `LossUnconfirmed`.
- A read of a listed disk's record: `complete.store` and every row stand
  as the tick's other reads left them, but for a shard whose replacement
  waits for that record. Its row reads `Replacing` with the blocker
  `StoreUnavailable` and prints no source. The tick keeps no answer of a
  listed disk's record behind it and sends no further call of the pass,
  and the next tick reads on behind that disk. A
  record that never reads keeps the pass open, and the failed read of it
  that each tick's `store:` line and the sealed status's
  `zones.store.outcomes.unavailable` count is the only sign of the open
  pass.
- A read of the restart read: `complete.store` and every row stand as the
  tick's other reads left them, and the volume stays due
  ([Tick timing](#tick-timing)). While that read is owed every host owes
  every attachment slot, so the plan finds headroom on no host
  (`Zone::headroom` in `crates/kestrike/src/failover/zone_loop/plan.rs`)
  and a row that waits on a host with headroom waits on that read.

So `complete.store` true shows that the census, each listed shard's
records, the lookups and the count read. It shows nothing of the restart
read, and no row does. The tick's line on a failed store read does
([Failed reads](#failed-reads)): the run counts every failed store read,
of any of the four kinds, and a tick with no failed send of a
store read prints no line `tick <n>: store: ...`. A record of a
listed shard that does not decode, and a volume record of a listed shard
that the store does not hold, change the status as a failed read of that
shard's records does and print no such line: no send of the read failed. An
`Unobserved` row's `ticks`
counts the consecutive ticks of the run, this one included, on which the
shard has read `Unobserved`, under any source.

Two readings wait on a tick that leaves a shard unread:

- The loop decides a lone volume loss only once `loss_ticks` consecutive
  ticks have each read every shard, every lookup and a complete volume
  listing
  (`Zone::assess` in `crates/kestrike/src/failover/zone_loop/plan.rs`).
  Until then the lost volume's shard reads `LossUnconfirmed`.
- The sealed status counts a lost volume under `zones.volumes.lost` for a
  shard the tick read, and for a shard the tick could not read where an
  earlier tick judged the volume lost. A volume that turns lost while its
  shard is unread is counted on the first tick that reads the shard, and
  `volume-lost` fires on that status. A lost volume of a shard the tick
  read is counted while other shards are unread, and `volume-lost` fires
  on that status too. The row states no guard on `zones.flags.store`: a
  status that counts no lost volume ends its firing whatever that flag
  reads, so a volume that is lost behind the end of another pages while a
  shard stays unread. A
  volume whose last judgement read lost stays counted through a tick whose
  volume listing failed, and through each complete listing that shows the
  volume in state `error` while it reads impaired or has no health: the
  listing behind a failed one, a listing outside the listing gap and a
  late listing each start the volume's error run anew
  ([A tick that runs over](#a-tick-that-runs-over)). A tick that cannot
  read the volume's shard counts it under the same two conditions, and the
  first complete listing that omits the volume or shows it in another
  state takes it out of the count while the shard is still unread. A
  volume that the shard's record no longer names active stays counted
  through unread ticks while the listing shows it in state `error`, until
  a tick reads the shard. One second loss still pages nobody: where that
  record's new active volume is judged lost on the first tick that reads
  the shard, that tick counts the new volume in the place of the kept
  one, every status counts the same number, and the firing that stands is
  the first volume's. So `volume-lost`
  keeps one firing for a volume that stays in state `error`, across
  failed listings, across a loop that stood still between two ticks or
  inside one, and across a tick that read neither the volume's shard nor
  the volume listing. A tick whose directory file the loop refuses reads
  no shard and no listing: its status counts the kept volume lost beside
  `zones.flags.store` false, and each
  complete listing behind the refusal counts the kept volume lost while
  it shows state `error`. The count alone is carried. The loop's
  judgement and its plan read the listings as before: on a tick that
  carries the count the shard reads `VolumeImpaired`, or `Unobserved`
  where the tick could not read it, and no replacement
  starts on a carried count. A loss that begins while every tick starts
  the error run anew, as under a standstill behind each tick, is judged
  lost by no tick and raises no page: the shard reads `VolumeImpaired`
  on each tick, and `shard-blocked` is the sign. A loss that begins while
  its shard is unread is counted by no status until a tick reads the
  shard. Behind ticks that read neither the store nor the volume listing
  the page comes one tick behind the first complete tick, where the error
  run begins. While the store alone fails the listings carry the error
  run on, and the page comes on the first tick that reads the shard;
  `store-unread` is the sign until then, from the sixth such status. A
  loss that begins while the directory file stands
  refused pages only once the file is admitted again, on the
  `loss_ticks`-th complete listing in a row behind it. The tickets
  `sources-unread`, `instances-unread` and `volumes-unread` each need six
  statuses in a row, so they are the sign of a refusal that lasts six
  statuses. A shorter refusal raises none of the three, and the page
  follows on the `loss_ticks`-th complete listing behind it. A refusal
  that alternates with admitted ticks raises none of them and no page:
  each tick admitted behind a refused one reads the lost volume's shard
  `VolumeImpaired`, and `shard-blocked` fires on the third such status.
  Each start of the service counts a volume's
  `error` observations from its own first complete listing, so a run
  counts none lost until its `loss_ticks`-th complete listing in a row.
  A run that keeps the refusal of the run before it reads no listing
  and counts, until it admits a directory, what that run's last status
  counted.
  The firing ends, and the volume pages again, where the evaluator
  accepts one of those statuses that counts none lost. So one volume that
  stays lost can page once
  for each start, and a count of 0 early in a run is the run's own and no
  sign that the volume came
  back ([the device guide](../runbooks/failover/RB-route-device.md) holds
  the whole reading). A volume that left state `error`
  counts by that listing's judgement at once (LOST-CARRIED in
  `crates/kestrike/src/failover/report/status/build.rs`). The row fires
  again at each status whose count is above the last one read. A loss that
  begins while another volume counts as lost raises that page where it
  raises the count: two losses that begin on one status raise one page,
  and one that takes the place of a volume that stopped counting raises
  none.

The share of ticks that leave a shard unread grows with the zone. As an
example, where each send is lost independently with one chance in 1,000 and
a tick makes its 1 + 3 x shards reads, a zone of 1,000 shards loses three
reads a tick in the mean and reads every shard on 997 ticks in 1,000: the
three in 1,000 that leave a shard unread lose a read at both sends. With
each read sent once, the same zone read every shard on one tick in twenty.
A zone of 4,096 shards loses 12.3 reads a tick in the mean and more than
16 on 12 ticks in 100, so it reads every shard on 87 ticks in 100.
The share holds for a lost send that runs to its deadline of 1 s and for
one that is closed at once. In runs of this service against a stand-in
table that lost one request in 1,000, made with one read a call,
the zone of 4,096 shards read every shard on 266 ticks of 305 where each
such send ran to its deadline, and on 128 ticks of 150 where each was
closed at once. The two kinds differ in the tick's length: a send that
runs to its deadline adds 1 s to its tick, and the mean tick of that zone
took 14.5 to 15.0 s in those runs, past the default `tick_us`
([A tick that runs over](#a-tick-that-runs-over)).
Failures with one cause cluster, so the same rate can give another share,
and a second send that follows its first within a read's time meets the
same cause more often than an independent chance gives. A call sends its
16 reads at once, so a brief fault that loses all of them takes the
tick's 16 second sends in that one call, where a loop of one read a call
lost one read to it: the reads that a later fault of the same tick loses
then fail at their first send, and the next tick starts at their shards.

The share of ticks that read a complete volume listing falls as the
account's volumes in the zone grow. A listing sends each page once
([A tick that runs over](#a-tick-that-runs-over)), so it reads complete
only where EC2 answers every page of both describe actions. As an
example, where EC2 refuses each request independently with one chance in
100, as with `RequestLimitExceeded`, a listing of 4,100 volumes, 46 pages,
reads complete on 63 ticks in 100 and one of 8,200 volumes, 91 pages, on
40. With one chance in 20 the first reads complete on 9 ticks in 100 and
the second on fewer than one.

At the default `loss_ticks` of 2 a lone loss is decided on a tick that reads
every shard, every lookup and a complete volume listing and follows such a
tick, so it waits for two of them in a row.
Where `q` is the share of a zone's ticks that read all three, and a tick
reads them with that chance whatever the tick before it read, the wait is
`(1 + q) / q^2` ticks on average, counted from the first tick behind the
volume's turn to `error`, that tick included: 2 ticks at `q` 0.997, the
zone of 1,000 shards above where every listing reads complete, a wait that
ends on the tick behind that first
one, and 2.5 ticks at `q` 0.87, the zone of 4,096. The wait is 420 ticks,
70 minutes at the default `tick_us`, at `q` 0.05, which the zone of 1,000
shards meets where one send in 125 is lost. It is 8.7 ticks at `q` 0.40,
the listing of 8,200 volumes above beside a store that answers every read.
A tick's status line
prints `store` and `volumes` in `complete=` where the tick read every shard,
every lookup and a complete volume listing, so a zone's
journal gives its `q`: the share of its status lines that print both.
Such a tick is still no complete view for a lone loss while a volume that
the zone's records name has no health: another shard's active volume, the
spare its record names, or the volume that its receipt of a later
generation records as created. The tick's document then counts that volume
under `part.volumes.unknown`, and the lost volume's shard reads
`LossUnconfirmed` on it. A loop that acts ends that wait where the first
shard's own volume reads available again: it withdraws that attempt and
retires the created volume, and the second loss is decided once
`loss_ticks` complete views follow the retirement. This service acts on
nothing, so here the state stands until the volume lists a status value or a
person acts.
This service writes no receipt, so the decision lasts
for its tick alone: the shard's row reads `Replacing` at `Open` on each tick
that is the second or a later one of such a run, and `LossUnconfirmed` on
every other tick that reads the shard, for as long as the volume stays lost.
Where a volume listing fails, the row reads the shard's state without the
volume on that tick and `VolumeImpaired` on the first tick whose complete
listing follows it, since the error run starts anew.
In the example the row reads `Replacing` on 994 documents in 1,000 at 1,000
shards and on three in four at 4,096. `volume-lost` and `shard-blocked`
keep one firing each through those changes. At the last generation a
replacement can activate the decided row reads `ReplacementExhausted`, and
`replacement-exhausted` keeps one firing as well, on each of the three
roads into that
state (EXHAUSTED-CARRIED in
`crates/kestrike/src/failover/report/status/build.rs`). On the road of a
lost volume the status counts the
shard under `zones.blockers.replacement-exhausted` on each later tick that
counts its volume lost and whose row reads none of `Replacing`,
`ReplacementHeld` and `RetirementRequested`. On a tick that decides no
loss the row reads there as it does below the last generation:
`LossUnconfirmed` on each tick that reads the shard and is not the second
or a later one of a run of ticks that read every shard, every lookup and a
complete volume listing, the shard's state without the volume on a tick
whose volume listing failed, and `VolumeImpaired` on the first tick whose
complete listing follows that one. On such a tick the count stands beside a row with another blocker and
`.shards[] | select(.blocker == "ReplacementExhausted")` does not name
that shard: take the shard
from an earlier or later document whose row reads the blocker. A tick
whose own judgement reads the volume lost, whose row reads `Protected` and
on which the owner's fresh report holds a serving entry for the shard at
the record's tenure, as for a shard of single reach whose owner serves
again, ends that count, and a later loss of the same tenure fires the row
again. On the second and the third road no volume is lost, and
`volume-lost` does not fire beside the page: a shard of single reach at
that generation reads `ReplacementExhausted` on the evidence of its
tenure. On the second road the instance listing
shows its tenure's bound instance terminated. On the third road the
owner's host reads `Live` and its report holds the shard's entry parked
and refused on a device that is not the recorded one: `entries.phase`
parked, `entries.ended` `refused` and `entries.metadata` `other-device`
or, under a committed label, `blank-device`
([RB-route-recovery](../runbooks/failover/RB-route-recovery.md#an-owner-entry-that-reads-entriesmetadata-other-device-or-blank-device)).
The volume and the instance can both read sound there, so a person who
finds both sound reads that entry in the report of the owner's host. A tick judges
the evidence where it reads each input the evidence rests on (`tick_judges`
in `crates/kestrike/src/failover/loss.rs`). On the second road the input
is an instance listing that is whole and in time. On the third road it is
the verdict of the owner's host: `Live` and `Lost` judge it. A host
that reads `Unknown` or `Conflict` leaves it unjudged, as behind a failed
instance listing or a report that has not advanced inside the fresh
window, and so does an instance listing that comes late. At `Attached` reach the evidence of both roads
also rests on a volume listing that is whole and in time. A shard keeps
its row through a tick that leaves an input unjudged, the
state and the blocker, and with the row its count (`ZoneLoop::prove` in
`crates/kestrike/src/failover/zone_loop/succession.rs`), so the path names
the shard in that document as well. A shard of single reach whose volume
counts lost beside that evidence is counted on the road of the lost
volume: on a tick that leaves the evidence unjudged its row reads
`Protected` or
`LossUnconfirmed` beside the kept count. A tick that leaves the
shard's record unread prints its row `Unobserved` and keeps the shard for
the tick behind it, on the road of a lost volume while LOST-CARRIED keeps
the volume counted lost; a status of such a tick prints no `store` in
`complete`, and the alarm row passes it by. On the second and the third
road the first
tick that reads the record and judges the evidence, and whose
row reads another state, ends the count, and a later reading of the state
fires the row again.

The store table has to give a tick's reads as the survey asks for them,
and the survey asks for them at the tick's start. It holds at most 16
reads in flight, so it asks `16 / c` reads a second for a call time of `c`
until its reads are sent: 2,286 a second at 7 ms a call and 8,000 at 2 ms,
where a loop of one read at a time asked 143 and 500. For 1,000 shards at
7 ms a call that is the survey's 3,001 reads in 1.33 s, about 2,260 of
them in its first second, and nothing for the rest of the tick period; the
mean over the default `tick_us` stays 300 a second. A table in provisioned
mode therefore takes a read capacity at or above what the survey asks in
one second, the smaller of its `1 + 3 x shards` reads and `16 / c`, and
not the tick's mean: a table sized at the mean serves each survey's first
second from capacity it left unused before. That capacity counts in read
units, and DynamoDB counts one unit for each 4 KB of a strongly consistent
read, so the reads of that second are counted each at its units. A shard
record, a volume record and a receipt stay below 4 KB and cost one unit
each. The census record holds 10 bytes and 28 for each listed shard
(`CENSUS_ENTRY` in `crates/kestrike/src/failover/standbys.rs`): it costs 7
units at 1,000 entries and 29 at 4,096. A read of page 0 costs up to 100
units, the item limit of 400 KB, so a tick that reads page 0 of a full
group of full pages asks 1,600 units in one call. The provider's guide says that
a table keeps up to 300 s of unused capacity for such bursts and can spend
it on its own work without notice, and it gives one partition of a table
at most 3,000 read units a second ("DynamoDB burst and adaptive capacity"
in the Amazon DynamoDB Developer Guide, read on 28 December 2026). A
zone's keys can stand in one partition: at 2 ms a call the survey asks
8,000 reads a second and passes that figure for as long as it lasts,
0.38 s for 1,000 shards, in either billing mode, and at 7 ms a call it
stays under it. The tree holds no measurement of a deployed table at
these rates.
A table that throttles answers the reads behind its capacity with an error
code, which the loop sends once ([above](#store-reads)): those shards read
`Unobserved` on that tick. Under such a table the page for a lost volume
comes late: in runs of this service against a stand-in table that gave
fewer reads a second than the survey asks, `volume-lost` came 81 s behind
the loss in a zone of 1,000 shards and 450 s behind it in a zone of 100,
where a table that answered every read gave 11 s. A zone's table is sized
so that this does not stand, by the rule above and the store table of
[Sizing a zone](../sizing.md#a-worked-example). Each tick starts its reads
at the first shard that the tick before it left unread, so the shards
those reads reach move through the list. A table whose capacity refills
while the survey runs answers the tick's first groups whole and then a few
reads of each later call, and those go to the same two or three shards of
each group on every tick. The start moves on by the shards read in a row
from it alone, so a shard waits more ticks than `n / k` gives for the `k`
shards that the document counts as read: at 1,000 shards and 300 reads a
second, with one second of them kept, a tick read 224 shards, 112 of them
in a row, and a shard stayed `Unobserved` for 8 ticks in a row; at 100
shards and 34 reads a second a tick read 4 and a shard stayed `Unobserved`
for 91. Its row's `ticks` counts them. A table that
answers fewer reads of a tick than the first shard of a group needs, 34
for a full group with no spare ([above](#store-reads)), leaves every
shard `Unobserved` on every tick. The way out is the table's read
capacity, at or above what the survey asks in one second.
`store-unread` fires on the sixth consecutive status that counts an unread
shard. The row reads the zone's count (`zones.blockers.store-unavailable`),
so the six statuses need not count the same shard. A status that counts
none ends the firing, and the row fires again only once 30 consecutive
statuses have counted none (`again` of the row in
`crates/kestrike/src/failover/report/alarms.json`): a count that returns
sooner raises no second ticket.

That rate is this service's alone: the zone's owners and waiting hosts use
the same table. An owner's view reads the volume record and the shard record
once each view period, the `view_us` of the owner's configuration file
(`crates/kestrike/src/host/duties.rs`), and a host that waits as a standby
or in no role makes the same two reads once a view period (`stand_by` in
`crates/kestrike/src/host/recover.rs`). Each of them reads `2 / view_us`
times a second whatever its load: 40 at a `view_us` of 50,000 microseconds
and 0.8 at the longest one the owner's file admits, 2,500,000. An owner's
view that finds its volume record at another version than the owner last
read reads the shard record once more (`Client::read_view` in
`crates/kestrike/src/storage/store/client.rs`), so an owner makes one read
more for each of its views that meets a commit of its volume record, and at
most `3 / view_us` a second beside one view for each run of failed step
writes and, on a shard of single reach, one for each run of failed views
(both below): 60 at a `view_us` of 50,000 microseconds and
1.2 at 2,500,000. Each of these reads is one strongly consistent `GetItem`
of an item below 4 KB, which DynamoDB counts as one read capacity unit: a
volume record encodes to at most 1,231 bytes and a shard record to at most
313. At the
default `tick_us` this service reads 0.3 times a second for each shard, so
one owner at a `view_us` of 50,000 asks 133 times this service's rate for
its shard.

An owner also writes the shard record. Once its suffix is open, a step is
due each view period, and sooner once 1,024 blocks stand uncertified, once
the head comes within 1,024 blocks of the reserved end, or while a PUT
that found no room waits for the certified end that returns a removed
object's place (`Duties::needed` in `crates/kestrike/src/host/duties.rs`).
A step sends at most
one write, which raises the certified end, the reserved end or both: the
certified end to the suffix's durable prefix, where that prefix passed it,
and the reserved end with a raise of the certified end where four steps and four
margins lie between the sampled head and the journal's capacity, and in any
step where the head came within the margin of it, 1,024 blocks stand uncertified
or a PUT asks for room past it (`suffix_step` in
`crates/kestrike/src/storage/checkpoint.rs`). A step is due behind each
checkpoint the owner publishes as well, and writes only where it finds blocks
to certify or room to reserve. A handoff or a publication that comes due makes
one step due too. Each checkpoint the owner
publishes is one write more, beside those of the step behind it. So an owner's writes follow its changes, about
one for each change while they come further apart than a view period. Under
a steady load one step is due each view period, and one more comes sooner
each time the head comes within 1,024 blocks of the reserved end, which a
step sets 2,048 blocks past the head (`suffix_bounds` in
`crates/kestrike/src/host/plan.rs`):
once for each 1,024 blocks the journal grows. So where no PUT waits for room
the writes stay at or below
one a view period and one for each 1,024 blocks of growth, which is 1.05 a
view period where the journal grows by 50 blocks in it,
and come to about one for each 1,024 blocks under a faster load,
beside the writes of its checkpoints, its purges, its rolls and its starts.
These counts are those of a delta region of 8,192 blocks or more, a
`keys_max` of 2,048 or more. In a smaller region of 1,024 blocks or more
each 1,024 here reads 128 and the 2,048 reads 256 (`SUFFIX`), and in one of
fewer blocks 32 and 64 (`SUFFIX_SMALL`).
A purge that no page the owner committed
already fences costs a write of its own: the owner acknowledges an invalidate
only once it wrote the key's coverage page, whole, with the other invalidates
it then holds for that page, and no view period bounds those writes
(`Job::Page` in `crates/kestrike/src/host/duties.rs`). A page grows to the
shard's `page_cap`, and DynamoDB counts a write by the item's size, so such a
write takes many times the capacity of a shard record's. So the cap is the
price of a purge: a write of a full page of 65,536 bytes takes 64 units, and
one of 16,384 bytes takes 16. By count, a page of 65,536 bytes that takes one
new key a write until it is full writes 44.7 MB for its 65 KB of entries, and
four pages of 16,384 write 11.2 MB for the same keys. So for a shard whose
keys are purged one by one, create more pages of a smaller cap; the bytes that
a start writes and the room for keys stay the same. A change is a
publication, an invalidation, an eviction or an expiry
(`crates/kestrike/src/host/plan.rs`): a workload's changes a second are its
puts, its purges, a save's and a delete's among them, and, once the volume
is short of room, the removals that make room for its puts, each an expiry
or an eviction. An object that reaches its time to live on a volume with
room stays in place and is no change.

A table in the provisioned mode therefore takes a read capacity at or above
`2 / view_us` for each owner and each waiting host, and one read more for
each view of an owner that meets a commit of its volume record, with this
service's rate
beside it, and a write capacity at or above the owners' writes. The store
class sends each request once, so a read the table throttles is a failed
read and a write it throttles is counted as one of unknown outcome
(`crates/kestrike/src/storage/store/dynamo.rs`). Behind a step's write that
ends with a store error, the owner sends one view and one step ahead of
their periods, and behind a second such write before a step commits it
waits for the period (`Duties::stepped` in
`crates/kestrike/src/host/duties.rs`). So each run of failed step writes
costs one view's reads and one write more, and an owner whose every write
fails sends one view and one step each view period. An owner of single reach
serves inside the window that its last answered view opened, so behind a view
whose read of the shard record failed it sends one view 1 ms later, and
behind a second such view it waits for the period (`Duties::viewed` in the
same file). A start whose role read
fails ends `Rerun::Records` and comes up no sooner than its supervisor's
next run (`crates/kestrike/src/host/incarnation.rs`), so a table below the
owners' rate costs starts, the planned restarts among them. On a shard of
single reach it costs reads first: a view whose read of the shard record
the table throttles closes the owner's serving window until the view 1 ms
behind it, and a second such view in a row for one view period
([On a local NVMe device](../sizing.md#on-a-local-nvme-device)).

An owner writes a throttled coverage page again, and it sizes its page jobs
by what the table answered. Where the table throttled at least half of a
job's writes, the writes of pages tried again behind a throttle left out,
the next job carries as many pages as that job had answered. Where it
throttled none of those writes, or no write of the job, the next job
carries twice as many, up to sixteen
(`Done::Page` in `crates/kestrike/src/host/duties.rs`). While sixteen
throttled pages wait, a job begins no other page and writes the waiting
pages whose hold ended, the oldest first (`Duties::cover` in the same
file), so a write the table admits carries the page that waited longest:
one owner offered 89 invalidates a second on 1,429 write units a second,
its eighth of a table of 11,429, is acknowledged 17,324 of 21,362 in 240 s
in the cases' model, 15.2 entries a page write. Sixteen pages that the
table throttles without end hold the writes
of every other page. So a table at its
write limit acknowledges an owner's invalidates at the rate it admits their
pages. DynamoDB counts a write unit for each KB of the item, so a page of
400 KB takes 400, and a table of 40,000 write units a second admits 100
such pages a second.

A start asks the table for more than service does. A restart, a takeover
and a fresh activation each write every coverage page of the shard once,
under the new session, before the owner serves (`Fencing::fenced` in
`crates/kestrike/src/storage/cache/coverage.rs`). That is the shard's page
count times a page's KB in write units. A pass sends its reads and then
its writes in store calls of up to 64 pages, one request a page, with the
requests of a call out together (`Store::at_once` in
`crates/kestrike/src/storage/store/contract.rs`; `IDLE_CONNECTIONS` in
`crates/kestrike-aws/src/wire.rs`). A call carries fewer where 64 pages of
the shard's `page_cap` pass 6,553,600 bytes, the bytes of sixteen items of
400 KB: as many pages as those bytes hold at the cap and sixteen at the
least, so 38 pages at a cap of 172,003 bytes and sixteen at a cap of
400 KB (`Store::call_bytes`; `CALL_BYTES` in
`crates/kestrike-aws/src/dynamo.rs`). The requests of one call share a
deadline of one second, and the bound keeps what a call asks of the host's
link inside that second at what a call of sixteen full pages asks: 8.7 MB
of request or reply bodies, 70 Mbit/s for each starting owner, where 64
full pages would ask 35 MB and 280 Mbit/s. A serving owner's page job
stays at
sixteen. Behind a pass with a read that returned no value the fence waits
100 ms. Behind a pass whose reads all returned and that held a throttled
write, or a write that the store refused on its version condition, it
waits 1 ms (`FENCE_PACE_US`), so it asks such a page again one read call,
one write call and 1 ms later. Where at least half of that pass's pages
were held in one of those ways, the next pass
carries at most as many pages as that one had answered, and one where it
had answered none; where fewer were, the limit stays as it
was. That limit bounds a pass's reads and its writes alike only while no
page stored in page format 1 that a pass of the fence read stands
unfenced. A pass that read such a page writes no page while a page of the
shard is neither fenced nor read in it. While such a page stands
unfenced, each pass reads every page still unfenced, and the limit bounds
the pages it writes, cut to sixteen for each store call the fence has
left behind the pass's reads: the pages of format 1 it read ahead of the
others, each group in page order. The pass is charged one store call for
each sixteen pages it reads and one for each sixteen of them that it
writes, and a page that the limit left unwritten counts as no page left
unfenced. The limit is then every page at the first such pass where no
write of the fence was throttled or failed its condition before, doubles
behind a pass with no held page, goes to one page behind a pass with a
held write whose writes answered none, and to every page behind one where
a write answered. A pass kept from writing by a page neither fenced nor
read in it, whether or not it carried that page, and a read that returned
no value change it in no case. Behind each such pass with no held page
the fence tests its 600 s, also behind the pass that ends this. A pass that read every page still
unfenced and left none stored in page format 1 unfenced ends this, and
the fence carries by the page limit again.
Behind a pass that held a page in one of those ways the
fence starts no further pass once 30 s have
passed since the last pass that fenced a page, or since its first pass
where none has fenced one (`FENCE_SPAN_US`), and none once 600 s have
passed since its first (`FENCE_LIMIT_US`). So beside a writer that commits
a page inside every pass, a fence of one page ends refused 30 s behind
its first pass, and a fence of 1,024 pages that still fences a page
inside each 30 s ends refused 600 s behind its first. A pass that held no
page, outside the reading of every unfenced page, is
followed by the next whatever the time, within the fence's count of store
calls, which is four passes over every page at two calls for each sixteen
pages (`fence_calls`). Behind a pass under that reading with no held
page, the pass that ends the reading among them, the fence tests its
600 s first, as above, and ends refused where they have passed. A store class with no clock has that count alone:
there a read that returned no value and a write refused on its version
condition spend it, four passes for one page of a shard of up to sixteen
pages, and a throttled write ends the fence. So a fence that the table admits a page inside
each 30 s keeps what it wrote and ends fenced, 600 s behind its first
pass at the latest, and a fence that fences no page for 30 s ends
refused. A start whose table throttles every page write asks one page a
pass for those 30 s, one request in flight: for 430 pages that is 2,860
store calls at 10 ms a call and 20,018 at 1 ms, half of them reads of one
page. Over a shard whose pages stand in page format 1 each of those
passes reads every page still unfenced instead, in read calls of up to 64
pages, and writes one. The
next start fences under its own session and writes every page again, so a
start that ended this way leaves the next one nothing.

A fence that gains says so to its host. From one status period behind the
fence's first pass on, a pass that fenced a page and left another
unfenced publishes a `Recovering` status with no entry, one a status
period at the most, under the run of the start, or of the standby whose
takeover fences (`gaining` in `crates/kestrike/src/host/recover.rs`); a
store class with no clock publishes none. The host's agent counts the
process's silence from that status as it does from the warm load's, so
the host's health bit stays true past the restart grace of 60 s while the
fence gains, and no standby is nominated for the shard beside it. A fence
that stops gaining publishes nothing more and ends within 30 s, inside
that grace. The 600 s are the time for which a load publishes its
progress status (`PROGRESS_US` in `crates/kestrike/src/host/agent.rs`),
counted there from the recovery's start; a fence that ran to them ends
refused.

The fence reads every page it writes. Each pass reads the pages it
carries, each with a strongly consistent read, and then writes them, so a
page whose write was throttled is read again in the next pass. DynamoDB
counts a read unit for each 4 KB of such a read: a full page of 400 KB
takes 100 read units a pass, one pass over 1,024 such pages 102,400 and
one over 2,400 pages 240,000. A read the table throttles is a read that
returned no value. The fence reads that page again in a later pass,
behind the wait above, so a table short of read capacity alone slows a
start to the reads it admits. A store that answers no read is asked every
page once and then one page a pass until the 30 s have passed.

A table therefore takes, for one start of its largest shard to end inside
30 s, a write capacity at or
above the page count times the KB of a page, divided by 30, with a tenth
more, and a read capacity at or above six tenths of that write capacity
beside the views' reads. A shard of fewer than 256 pages takes the read
capacity of 256 pages, 2,253 units a second for pages of 400 KB, and a
write capacity at or above the KB of one page. A page holds 48 bytes an
entry up to the shard's `page_cap`, so size the table by the full page. A
takeover under full pages of 400 KB asks 409,600 write units for 1,024
pages, 15,020 a second with the tenth, and 960,000 for 2,400 pages,
35,200 a second. The read capacities beside them are 9,012 and 21,120
units a second.

A table in the on-demand mode has no capacity to set and does not admit its
quota from the first hour. DynamoDB states that a new one sustains 4,000
write units and 12,000 read units a second, that one in use admits at once up
to twice its previous peak, and that a rise past that inside 30 minutes can
be throttled
([on-demand capacity mode](https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/on-demand-capacity-mode.html),
as read on 30 December 2026). A zone whose keys seldom change has a low peak,
so its first takeover of a full shard can meet the figure of a new table. The
figure is the table's warm throughput: `DescribeTable` replies with it as
`Table.WarmThroughput`, and `UpdateTable` raises it ahead of the need, for a
charge, and never lowers it
([warm throughput](https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/warm-throughput.html)).
Raise it to the two capacities above when the table is made, and again ahead
of a purge that asks more. A raise takes a time that depends on its values
and on the table's size, by the same page, which gives no figure.

An owner ends no tenure by its changes: a tenure takes each journal block
and each checkpoint slot again
([How a tenure ends](../sizing.md#how-a-tenure-ends)), so the table takes
no start at the pace of a zone's changes. In one run of another session on
a simulated NVMe device an owner of 10,000,000 objects under 1,000 changes
a second ran one tenure for the run's 1,600 s, over 2,430,472 journal
blocks, 37 times its region. While objects change the table takes three
things:

- **The certified ends.** They are the steps' writes of the shard record,
  as stated above, one write unit each. At 1,000 journal blocks a second
  and a `view_us` of 50,000 an owner asks at most 21 a second where no PUT
  waits for room, and one write more for each checkpoint.
- **The pages.** A purge that no page the owner committed already fences
  takes a write of its key's whole page, shared with the purges that the
  owner then holds for that page: 400 write units on a page of 400 KB.
- **The views.** An owner and a waiting host each take two read units a
  view period, and an owner one more for each view that meets a commit of
  its volume record.

A start writes every page beside them where a person or a build restarts an
owner, where a standby takes over, where a process ends, and once behind a
write of the metadata area that ended without a success the device posted.
Size the table at what the owners ask while they serve and, above it, at the
capacity of one start at the least. Starts that overlap share what the table
admits:
each fence then ends later than 30 s, and all of them end where the
table admits each a page inside each 30 s and all its pages inside
600 s. In the model below, with owners that each start once in 303 s, four
owners of 430 pages of 400 KB on 6,307 units a second, the capacity of
one start, end each start of ten in a row where
two of their starts overlap, and 48 such owners on 54,494 units
end each start of 600 s behind ten shards that restart
together.

A start that the fence ended shows as a row: the host's entry reads
`entries.recovery.check` `coverage`, or `unresolved-page` for a fresh
activation, with no store class, on each start. The row names no cause:
unavailable reads and writes of unknown outcome end a fence the same way.
An owner that serves on the same table counts its throttled page writes in
`entries.store.unknown`. No check refuses such a start ahead of its first
write: the owner holds no figure of its table, and the shard record holds
the page's cap and not what the pages hold, so a check would refuse starts
that end in a second. The act begins at that row: read the shard record's
`pages` and `page_cap`, work out the two capacities above, and have the
table's write capacity and read capacity raised to them
([RB-store-degraded step 3](../runbooks/failover/RB-store-degraded.md#step-3-verify-the-backlog-drains)).

A model of the table gives the figures their margin. It holds one second
of the table's write units in reserve, admits a write while the reserve
covers its units and charges a throttled write nothing; a store call
takes 10 ms and carries sixteen pages of 400 KB, the bound above. At the
page count times the KB of a page, divided by 30, with no tenth more, the
first start fences 1,024 pages of 400 KB in 29.7 s, at 13,654 units a
second, and 2,400 pages pass the 30 s at 32,000: a start has fenced 2,358
of them by then. With the tenth, 15,020 units a second fence the 1,024 pages in
26.9 s and 35,200 fence the 2,400 in 27.8 s. With the reads unlimited
those two starts send 2,899 and 5,872 page writes, 2.8 and 2.4 a page,
and read a page ahead of each: 289,900 and 587,200 read units, 10,762 and
21,126 a second, above the six tenths, 9,012 and 21,120; a start takes
each read unit the table admits it.
At 40,000 units a second the first start fences 1,024 pages of 400 KB in
9.9 s and 2,400 in 24.5 s. A slower store asks more. At 30 ms a call the
1,024 pages end in 28.3 s with the tenth, and the 2,400 pages pass the 30 s
at 35,200 units and take two tenths over the formula, 38,400, for 28.6 s.
At 100 ms a call one pass over the 2,400 pages takes the 30 s by its calls
alone, so the start ends inside them only where the table throttles no
write of that
pass, at 60,800 units a second in the model; the 1,024 pages pass the 30 s
at 15,020 units, with 880 fenced by then, and take 20,481 units for
28.0 s. Pages that a call carries 64 of gain by the wider call. With the
tenth, 1,024 pages of 100 KB end their first start in 26.5 s at 3,755
write units a second and 2,400 such pages in 26.7 s at 8,800; at 30 ms a
call they end in 26.8 s and 27.5 s; at 100 ms a call the 1,024 end in
28.1 s and the 2,400 pass the 30 s with 2,373 fenced. With the
reads unlimited the 1,024 pages of 100 KB ask 2,758 read units a second,
above their six tenths, 2,253, and the 2,400 pages 5,560, above theirs,
5,280; held to the six tenths those two starts end in 26.4 s and 26.7 s,
and for that time a start takes each read unit the table admits it. At
4,000 units a second three shapes
pass the 30 s: 1,024 pages of 400 KB, with 303 fenced by then, 2,400
pages of 400 KB, 294, and 1,024 pages of 205 KB, 592. The first of them
ends fenced inside 104 s, on its second start as on its first; with no
write admitted from 50 s on it ends refused at 80 s, 30 s behind its last
fenced page; and 2,400 pages of 400 KB at 1,000 units a second end refused
at 600 s with 1,498 fenced at the most. At 4,000 units a
shard ends its first start inside the 30 s where its pages take 102,400
units or fewer, as
256 pages of 400 KB do in 24.8 s. With the reads limited the same way, one
second of the read units in reserve and a throttled read charged nothing,
the two starts with the tenth end at six tenths of their write units in
26.9 s and 27.8 s. A small shard ends its start there as well, since the
fence waits behind a read that returned no value: of the page counts from
28 to 299 at 400 KB each ends its first start inside the 30 s but 28, 29,
30 and 32, which have fenced 25 to 30 pages by then. At the read units of 256 pages, with the KB of one
page in write units at the least, each shard of 1 to 300 pages of 400 KB,
of 205 KB and of 100 KB ends its first start, in 28.6 s at most. Below 28
pages the formula gives fewer write units a second than one page takes,
and the model's reserve admits no write of that page. The model is no
measurement of a table.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | `init` recorded the watermark, `run` stopped on SIGTERM or SIGINT after its tick in progress, `verdict` read the zone's volumes complete, whatever the verdicts it printed, `check` read a candidate that a loop admits behind the file it was compared with, or as a zone's first file where the configured path holds no entry, `install` put such a candidate at the configured path and synced its directory, `marks` printed the marks of a watermark file, `--version` printed a recorded revision, `--help` or `-h` printed the usage, `format-set` printed the set its executable's build declares, `sealed` printed the zone part of a sealed status that its reader accepted, `report` printed a host report that its reader accepted, or `running-file` read every digest it names. For `init`, `verdict`, `check`, `install`, `sealed`, `report` and `running-file`, standard output took the report. |
| 1 | `--version` of a build that recorded no revision, a version text, a help text or the lines of `marks` that standard output refused, or a report of `init`, `check`, `install`, `sealed`, `report`, `running-file` or a `verdict` with a complete read that standard output refused: the line reads `kestrike-reconciler: standard output: <error>`, and the command's work stands as at exit 0 ([Commands](#commands)). Otherwise: the store table failed to open (its `DescribeTable` call failed, returned an error or an unusable reply, or the table client's draw from the operating system's entropy failed; `DescribeTable reply is unusable` is the line for a table that is not keyed by one `HASH` key `pk` of type `S`, or that lists a replica, and `DescribeTable answered HTTP <status> with no code` is the line for a reply of another status than 200 that holds no error code; the unit starts the service again 75 s behind each such exit until the table is made as the `table` row of [Configuration file](#configuration-file) states), the core limit failed to set for another cause than a hard limit of zero (under that limit it is not set and the run goes on), the signal handlers failed to install, the boot clock failed to read, or the status writer's draw from the operating system's entropy failed. A boot clock that fails to read at the end of the withdrawing tick is named on standard error and the run exits 3. `verdict` reads the boot clock once, ahead of its one read, and exits 1 with no line on standard output when that fails. For `sealed`: the state directory holds no `status.sealed`, the file could not be read, the status reader refused its bytes, or the accepted status holds no part of the configuration's zone. For `report`: the report file is absent, could not be read as an input file, or the report reader refused its bytes. Each prints one line on standard error and none on standard output ([Commands](#commands)). For `running-file`: a digest reads `unread` on its line of standard output, with its cause, whatever the other lines read; a write that standard output refused ends 1 as well and can leave a first part of the lines, so standard output holds the word's lines only where it holds the `running` line, the unit's line and one line for each kept path, each ended by a newline ([Commands](#commands)). |
| 2 | The command line, the configuration or a file it names failed a check, the zone name does not extend the region's name, or the path of an input file passes the state directory or a symbolic link of procfs (`init`, `run`). For `check` and `install`: the candidate failed a check of the directory file, the file it is compared with failed one and no `--uncompared` stands, the loop's succession rule refuses the candidate behind that file, the candidate sets a host to `retired` that no `--retire` names or a `--retire` names another host, it retires a host that the compared directory does not list `draining` and that no `--lost` names or a `--lost` names another host, or `--uncompared` stands over a compared file that fails no check. For `check` and `install` also: `--prior` beside `--uncompared`, a `--prior` whose bytes have another digest than `--prior-sha256` names or that the configured file follows, a first or uncompared candidate that a start refuses for its shard count, a configured path in the state directory, or a state directory that stands and cannot be read. For `install` also: the configuration names another directory file than `--directory`, or the lock file is absent, is no regular file, or is the candidate or the configured file. Behind each of `install`'s, the configured name holds what it held. For `marks`: the file is refused as an input file is, is longer than a watermark file can be, does not decode as a watermark, or states a format version that the build does not read ([Commands](#commands)). For `format-set`: it could not read its executable, and then prints no set, or could not write its set. For `sealed`: `--field` names no field of the zone part, which the command line's check refuses ahead of any read. For `report`: the directory file failed the word's second read of it, which holds the file to the loader's checks, the configuration's zone among them. For `running-file`: a relative path, a path given twice, a `--kept` with no path behind it or any other argument, except `--version` and `-V`, which answer the version; the command line's check refuses each ahead of any read. |
| 3 | The store client withdrew (`ClientWithdrawn`) under its alarm: `Regression` (a record's version or value fell below its mark, or a marked record was absent), `Checkpoint` (at the adopted checkpoint's generation, a shard record named an earlier `(session, capture)`, the adopted `(session, capture)` with another slot or unit count, or no checkpoint in a form other than the cold fallback's clear; or, at the marked version, a shard record's checkpoint presence differed from the one the client last observed; or, above the marked version, a shard record named no checkpoint at the generation of the checkpoint the client last observed, either in a form other than that checkpoint's clear or with a version that rose over the mark by no more than its `E` did; the client's watermark log holds the last observed checkpoint with the record's mark, so a client that reopens on the log holds a record to it; the check holds that observation and the record it reads and no version between them, so a client whose last read stands below two writes that a faulty store both applied on one version admits a drop that erased the later writer's checkpoint, which ends at the version and the record of the observed checkpoint's own clear), `Log` (the watermark failed to record, or a batch unwound) or `Namespace` (a record named another store instance). Inspect the store before a restart; the watermark keeps the marks the client raised. A watermark write that fails prints its error once on standard error, ahead of the tick's status line, as `the watermark did not record: Input/output error (os error 5)`. The error is the failed write's own. It ends with the operating system's words where a system call failed, as for a failing disk, a full disk (`No space left on device (os error 28)`), a read-only file system (`Read-only file system (os error 30)`), the descriptor limit (`Too many open files (os error 24)`) or a name `watermark` that is gone (`No such file or directory (os error 2)`), and it reads `the watermark file has more than one hard link` for a second name, `the file watermark stands on another mount (mount ID <m>) than its directory (mount ID <n>)` for a cover, `invalid data` where the file has another length than the run gave it, and `entity not found` where the name holds another file than the one the run wrote. Where it reads `invalid data`, another writer changed the file, and the file can lack the marks the client raised. |
| 4 | The state directory failed a check, another process holds its lock, it holds no watermark (`run`: an empty directory reads ``no watermark is recorded; run `init` ...``, and one that holds another entry reads `the directory holds no watermark and holds another entry, ...`, the line `init` prints for the same directory, which `init` refuses too), already holds one or holds another entry without one (`init`), the lookup of a name the service writes there failed while the start held the input files to it (`init`, `run`), the recorded watermark failed to reload or states a format version that the build does not read, or a status failed to publish into it on a tick after which the store client reads admitted. The line reads `state directory <path>: <cause>` with the configured path, for `run` as for `init`. A `watermark` that the load or the reload refused reads as the file `watermark` with the condition the read met: `is no regular file`, `is longer than a watermark file can be, or its read ended short of its length`, `does not decode as a watermark`, or, behind a colon, `format version <found>, this build reads versions 2 and 3; run the binary that wrote it; the file stands as it was written` for a header that states a version the build does not read; one of another owner or mode reads `the watermark file is not a regular file of this user with mode 0600`, and one with a second name reads `the watermark file has more than one hard link`. A directory at the name `watermark` reads `is no regular file` where a start's load meets it, ahead of the table's open; a directory that took the name behind the load reads `the file `watermark`: Is a directory (os error 21)` behind the path at the reload, once the table is open, since the reload opens the file for writing. An error of the operating system at the load or the reload reads `the file `watermark`: <error>` in the same place, as `the file `watermark`: Permission denied (os error 13)` for a file of mode 000. A `watermark.tmp` that the open keeps reads `kept the staging entry "watermark.tmp" in <path>: <cause>` with the step that the open's one load of the `watermark` picks, or with the placement text or the read's own error in the step's place ([Commands](#commands)). An entry at `watermark.displaced` that the reload does not remove reads `the displaced name "watermark.displaced" holds an entry, and this write changed nothing: ...`, the record writer's line, once the table is open ([Commands](#commands)). A publish that fails on the withdrawing tick is named on standard error and the run exits 3. |
| 5 | `verdict` read the zone's volumes incomplete: the listing failed, or it named a volume in two forms, two rows of one volume that differ ([Verdict output](#verdict-output)). The first line reads `volumes=incomplete` and no volume line follows; one line on standard error names the first failure of a listing that failed. |
| 6 | `install` found the `flock` of the lock file, or of the directory that holds the configured file, held by another process; the line names which. The configured name holds what it held. |
| 7 | `install` read candidate bytes whose SHA-256 is not the one `--sha256` names. The configured name holds what it held. |
| 9 | `install` failed up to the placing of the new file: the read of the former file for its copy, the copy, the write or the sync of the new file, the sync of the directory, or the placing, which for a first file fails where an entry stands at the configured name. The line names the step and its error. The configured name holds what it held. A second run writes both files anew and keeps its copy under the next free name. The copy takes the first free of 64 names, `<directory>.kept.<digits>` and that name with `.1` to `.63` behind it, and where all 64 stand it fails with `<directory>.kept.<digits> and its 64 numbered names are taken`, until a person removes a kept copy that no repair needs. |
| 10 | `install` put the new file in place and could not confirm it: the sync of the directory failed, another file than the one it wrote stands at the name, or the configured path's directory is another one than at the start. The line names the cause and the kept copy with its digest. Behind a failed sync the configured name holds the new file and a crash can still leave what stood there; a second run with the same candidate writes the file anew and syncs the directory, and its exit 0 shows that later sync's return and nothing of the failed one. |

One more status ends a start of any command ahead of the command's own
first instruction. The executable holds the cache crate's native layer,
whose CPU check (`crates/spdk-sys/src/lib.rs`, under "CPU check") compares
the host's CPU with a set of features of the executable's native install.
On a host whose CPU lacks one, the process prints one line on standard
error and exits 126:
`kestrike-reconciler: refused: this host's CPU lacks <features>, which the native install in this process is compiled for (<core>); start it on a host whose CPU has them, or start a build made for this host's CPU`.
The line opens with the name the file was started under, the last part of
the first word of its command line: `kestrike-reconciler` for the file at
the shipped unit's path, and the file's own name for a staged or a kept
file that is started by its path, as
`kestrike-reconciler.staged: refused: ...`. Where the program names
itself in a line of its own, it prints `kestrike-reconciler` under any
file name. The features stand under the kernel's names for them in the
`Features` line of `/proc/cpuinfo`. The same file is refused at every
start on that host. The remedy is the service on a host whose CPU has
those features, or an executable built for that host's CPU;
[RB-control-plane step 3](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service)
states the cores the tree holds an install record for and the host on
which no build helps.

Under the unit the service manager names an ended run's exit in the
journal, as
`kestrike-reconciler.service: Main process exited, code=exited, status=2/INVALIDARGUMENT`.
`INVALIDARGUMENT`, `NOTIMPLEMENTED` and `NOPERMISSION` are its names for
the numbers 2, 3 and 4, and `FAILURE` for 1; it has none for 126, whose
line reads `status=126/n/a`. The words carry no cause of
their own: the cause is the program's line ahead of that one, and the
table above gives each number's meaning. `systemctl status` and
`systemctl show` hold an ended run's exit status and `InvocationID` while
the service manager keeps the unit loaded: on a unit that another loaded
unit refers to, as `multi-user.target` refers to an enabled one, and on
one that ended `failed`, as exit 2, 3, 4 or 126 leaves it. A unit that is
installed, stopped and referred to by no loaded unit reads
`inactive (dead)` with neither, so class a stopped unit by the fields
its reply shows and not by its enablement. A run that a stop ended leaves no
`Main process exited` line either: it exits 0 behind its tick in progress
and prints no line for its end, and the service manager writes the exit
line of a clean exit at its debug level alone (`unit_log_process_exit` in
`src/core/unit.c` at the tag `v252`). The journal holds the service
manager's `Stopping` line for the unit, the run's own lines up to its
last tick behind it, and the manager's `Stopped` line for the unit behind
those. Each of the two names the unit by its file name, its description
or both, as the manager's `StatusUnitFormat=` sets, as
`Stopped kestrike-reconciler.service - Kestrike zone reconciler (survey only).`
for both. The system manager writes
`kestrike-reconciler.service: Deactivated successfully.` between the two
(`unit_log_success` in the same file). Those lines are the one read of
such a run's end. A stop that outlasts `TimeoutStopSec` leaves
`State 'stop-sigterm' timed out. Killing.`, then
`Main process exited, code=killed, status=9/KILL` and
`Failed with result 'timeout'.`

## Configuration file

One JSON object, `"format": 2`. An unknown field is refused by name, and
so is a `null` in place of any field's value. Two fields separate a file
of format 1 from a file of format 2: `format`, and `replacement`, the one
layout that a build of format 1 gave every replacement of the zone. A file
of format 2 states no `replacement`, since a replacement of a lost volume
takes the `layout` of its shard in the directory file
([Directory file](#directory-file)). A file of format 1 is refused by its
format, with
`` configuration file: format 1, expected 2, which states no `replacement` ``
behind the file's path, whether it states the field or not, and a file of
format 2 that still states `replacement` is refused as an unknown field, by
that name. A file of any other format reads
`configuration file: a format other than 2` and no more: the line leaves
the file's number out. A build that reads
format 1 refuses a file of format 2 by its format as well, with
`configuration file: format 2, expected 1`, so neither build starts
on the other's file, and the file changes with the executable, in the order
that [Deployment](#deployment) states for an upgrade and for a way back.

Three refusals of the file print no value that it gives. A parse error
states the kind of its fault with its line and column, as
`a value of the wrong type at line 3 column 14`, or keeps the parser's
text where that quotes nothing, for a syntax error and for a missing or
repeated field, which it names. A file of another format reads one of the
two sentences above. A refused zone value reads the name of its check and
the requirement of that check, with the fields' names and no number of
the file; the paragraph behind the table of fields shows such lines. The
rule covers nothing else of a line. An unknown field is named as the file
spells it, where the name holds no control character and the text stays
inside 4,096 bytes, since a repair goes by that name. The line of an input
in the state directory names the `state` path. The lines on the directory
file and on the status key file name the paths this file gives, and the
line on a directory file of another zone prints both zone numbers. So the
opening words of a line do not show that the rest of it holds nothing of
the file.
A line that an earlier build wrote can hold more: the parser's message,
which can quote a value, the file's own number in `format N, expected 2`,
and in the two window refusals the window the file gave with the bound or
the settle time beside it, as `WindowSettle { window: ..., ... }` and
`Bounds(WindowTooShort { window: ..., ... })`.

| Field | Meaning |
| --- | --- |
| `state` | The state directory, an absolute path that holds no control character, such as a line feed. The service prints this path in its lines. |
| `region` | The AWS region the store and EC2 clients sign for, such as `us-east-1`. The service holds the word to the form of a label, 1 to 32 lowercase letters, digits and hyphens, and builds both endpoint names from it, `dynamodb.<region>.amazonaws.com` and `ec2.<region>.amazonaws.com`. No check reads whether the region exists. A `region` that names no region, or a region whose endpoints stand under another suffix, passes `init` where `name` extends it, and each start of `run` then ends at exit 1. Where the host's name service answers, the line reads `stage: Connect, step: lookup, kind: Uncategorized` and names the host the open asked, as `store table "<table>" at dynamodb.<region>.amazonaws.com` ([Name service and network path](#name-service-and-network-path)). |
| `table` | The store's DynamoDB table name. Make the table with one `HASH` key, the attribute `pk` of type `S`, with no sort key and no replica, in the one Region that `region` names: the run's `DescribeTable` check refuses a table keyed otherwise, or a global table that lists a replica, with `DescribeTable reply is unusable` and exit 1. A tick makes one read of the census and three for each listed shard, each one strongly consistent `GetItem`, 16 at a time, and a tick starts at most once per `tick_us`: 301 reads a tick for 100 shards and 3,001 for 1,000, which at the default `tick_us` of 10 s is 30 and 300 reads a second in the mean, asked at the tick's start at `16 / c` reads a second for a call time of `c`. Give the table the on-demand billing mode (`PAY_PER_REQUEST`), under which it sets no read capacity and admits at once what its warm throughput states, 4,000 write units and 12,000 read units a second for a new table, less than one start can ask ([Store reads](#store-reads)), or, in the provisioned mode, a read capacity at or above what the survey asks in one second for the zone's shard count ([Store reads](#store-reads)). That rate is this service's alone: each owner and each waiting host of the zone reads the table `2 / view_us` times a second and the owners write it, so a provisioned table takes its read capacity and its write capacity from the sum that [Store reads](#store-reads) gives. |
| `pages` | The most pages one zone listing reads per describe action, 1 to 65535. It must cover every volume and instance the account holds in the zone. The volume listing asks for at most 100 volumes a page and EC2 may return fewer, so the zone's volume count divided by 100 is a lower bound. Every page of one listing also shares EC2's 10 s deadline for that read: the volume listing spends one deadline on the pages of both `DescribeVolumes` and `DescribeVolumeStatus`, and the instance listing has its own. A listing whose pages do not arrive within its deadline leaves its source out of `complete` on that tick, whatever `pages` is. Write twice that lower bound, and 8 at the least: a listing asks for a further page only behind the token of the page ahead of it, so a `pages` above the need sends no request more, and one below it ends the listing at the bound on every tick, with `<action> holds a further page behind the page bound of <pages>` on the tick's line for its source ([Failed reads](#failed-reads)). The factor and the floor are this guide's choice: no run against EC2 stands behind them. The factor covers pages down to half their size: 800 volumes in pages of 50 read complete under a `pages` of 16, and in pages of 40 they end at the bound. A listing whose last full page carries a token needs one page more than its count gives. The deadline is a second limit, and no setting moves it or the page size: the pages of both volume actions have to arrive inside the 10 s, which leaves 217 ms a page for 4,100 volumes of every workload (46 pages), 109 ms for 8,200 (91), 45 ms for 20,000 (220) and 18 ms for 50,000 (550). The service prints neither the pages a complete listing took nor, on a tick that kept to `tick_us`, the listing's own time: the document's `ended_us - observed_us` is the whole tick's. A `verdict` run gives both for the volume listing ([Verdict output](#verdict-output)): `listed=<n>` is the zone's volume count, and the run's duration is one listing's time and its credential read's. |
| `writer` | The nonzero host number the reconciler status names as its writer. The number is this process's own: two reconcilers that run at one time never share one, on one zone or on two, the reconcilers of the other zones on the same table among them ([Status output](#status-output)). |
| `status_key` | The absolute path of the status key file, which holds no control character, such as a line feed. A line on the status key file prints this path. |
| `zone`, `name` | The zone's number and its EC2 availability-zone name, such as `us-east-1a`. The service holds `name` to its form alone: 1 to 63 lowercase letters, digits and hyphens that extend `region` in the shape of a zone name. No check reads whether the account holds a zone of that name, or whether it is the zone of the directory file's instances. Under the name of another zone the zone listings return that zone's volumes and instances, and under a name the account lacks they return none; both read as complete listings. What a person then sees: `init`'s line of the times and the first line of each run print the configured name as `name=<name>`, between the zone's number and the `writer`; the ticks print `complete=instances,volumes,store` as under the zone's own name; and each `status.json` reads `part.volumes.available` 0 and `part.volumes.unknown` at the count of the shards the tick read, one for each shard's active volume. A volume that fails in the zone the file was written for stays under `unknown` and never reaches `part.volumes.lost`, the signal of the page `volume-lost`. The ticket `volume-unjudged` fires at the thirty-sixth such status in a row, and it names no volume and no cause. Under such a listing no host of the zone reads `live` and none is confirmed lost, so the loop takes over no lost host: a shard whose owner died stays without an owner until a start under the right name. No other row of the alarm catalog fires for the name itself, and behind a lost host `shard-unserved` is the next that does. So read the printed name against the zone in which the directory file's instances run, at `init`, at each start and in the first line of a `verdict`. |
| `directory` | The absolute path of the fleet directory file, which holds no control character, such as a line feed. `run` and `check` print this path in their lines. |
| `report_period_us` | The host report producers' sealing period. The loop reads each host's newest report once a survey, and a report that the next one replaces ahead of that read is read by nobody: the alarm rows that fire on the rise of a count then take the report behind it as their first reading. At a `tick_us` equal to the period and a read whose place in the tick moves by up to one second from tick to tick, that is one report in 60 in the mean with no failed read, 0.7 to 1.8 in 100 by the hosts' clocks and phases, in virtual time over the loop's own reads; at half the period it is none, and one in 100 where one tick in 100 takes 15 s. This service's report source answers `Unreachable` for every host, so the figures are for the source that takes its place. A file with a period of 3000000, three seconds, or less is refused with `zone configuration refused: ReportPeriod`. The check stands ahead of the check of `Tick`, so such a file reads this line also where it states no `tick_us`, whose default of 10 s is above the period. A period that an earlier build admitted can be refused so: change it here before the new executable starts, by the repair that [RB-control-plane step 3](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service) gives for this refusal. On a zone that holds a shard of shared reach, the loop names a standby one step a shard a survey, behind a report of the candidate that advanced at or behind the first survey of that tenure, and each step carries the shard record's `(g, owner, E)` and refuses `Stale` at another: at one `E`, one tick to read the tenure, a report period and a tick to reserve, and a tick to designate, three ticks and one report period in all. A rise of `E` between two surveys, as a roll or a restart of the owner makes, delays that by no tick while the in-flight limit leaves the shard a unit and `writes_per_tick` covers every step of the tick's plan with the shard's step added: the plan then reserves a standby need's census slot again at the record's `E` and holds the step its host is due behind that reservation (`Start::next` in `crates/kestrike/src/failover/zone_loop/plan.rs`; the entry of 2026-12-29 on a reservation at a later attempt in `docs/DECISIONS.md`), so the reservation, the attach record and the attach request each take the tick they take at one `E`. On a tick whose plan holds `writes_per_tick` steps or more the reservation stands alone, behind the other steps, and the shard's step waits for a tick that covers it. The designation waits, as at one `E`, for a report of the candidate that advanced at or behind the first survey of the record's tenure (`Zone::undated`): beside an owner whose `E` rises ahead of each survey that is a survey on which the candidate's report advances, one report period later at the most. A rise between a survey and its actuation refuses that tick's reservation `Stale`, the step behind it waits, and the next survey goes on. A fresh need's slot, and a slot of another generation or owner, take the reservation alone and their next step on the survey behind it. A zone of single-reach shards, which take no standby, runs at any period the other checks admit. |
| `owner` | The owners' serving bounds: `registrant_max`, `retry_max`, `window`, `report_deadline`, `report_period`, `clock_error`. `window` is above the larger of `report_period` and `report_deadline`, plus `report_deadline` plus `clock_error`: a file with `report_period` 100000, `report_deadline` 1000000, `clock_error` 0 and `window` 1500000 is refused with `zone configuration refused: Bounds(WindowTooShort)`: such a file needs a `window` above 2000000, a number the line does not print. A `window` that an earlier build admitted can be refused where `report_deadline` is above `report_period`: raise it here and at the owners before the new executable starts. The loop reads `report_period` for that check and prints it; no other rule acts on it. Each owner's own loader refuses a `report_period_us` below 10000 (`DEVICE_REPORT_PERIOD_FLOOR_US` in `crates/kestrike/src/host/config.rs`), so state here what the owners' files state. A longer `window` also lengthens the time in which a displaced owner on a path with no device fence can answer. The service holds `window` to `detach_settle_us`, both read as microseconds, the unit of an owner's `window_us`: `window` times 1226000 stays below `detach_settle_us` times 774000, which takes the window on a clock 226,000 parts per million slow and the settle time on a clock 226,000 parts per million fast (`CLOCK_RATE_PPM` in `crates/kestrike/src/failover/single_reach.rs`; WINDOW-BELOW-SETTLE at the field `detach_settle_us` of `ZoneConfig` states what a window that reaches the settle time leaves open). The default `detach_settle_us` of 300 s admits a `window` up to 189396411, and a file with a `window` of 189396412 is refused with `zone configuration refused: WindowSettle`: raise `detach_settle_us`, or lower `window_us` at each owner and `window` with it. A file that an earlier build admitted can be refused so. The service reads `window` as this file states it and opens no owner's file, so it stays with the operator to keep `window` at the longest `window_us` of the zone's owners: an owner whose own file states a longer window serves under it, and no check of the service reads that. The owner's own loader refuses a `window_us` of 75758565 or more and a `registrant_max` below 3, whatever this file states, so a window below that and above `window` is what is left for the operator to compare. |
| `lab_acts` | Optional, and a lab build's alone: the member that asks the service to carry its plans out, with its members `assignment`, `host_key` and `takes_over` ([The acting start of a lab build](#the-acting-start-of-a-lab-build)). A file without it plans in every build, and a build without the lab cfg refuses a file that holds it, by the member's name. |

A whole file follows, this guide's one example of it, with the paths of
[Deployment](#deployment). It states the twelve fields that every file
holds, and in `owner` its six: a file that lacks one of them is refused
with `missing field` and the field's name. `region`, `table`, `writer`,
`zone` and `name` are the site's and `report_period_us` is the sealing
period that the zone's host report producers run with, so the example's
values for them pass the checks and are no values of a deployment. `owner`
repeats the bounds that the zone's owner processes run with, in the
owners' microseconds: the example's four times are a window of 10 s, a
Report period of 1 s, a Report deadline of 100 ms and a clock error of
1 ms, a set that an owner serves under while its volume answers each
Report inside 100 ms
([The serving bounds of an owner](../sizing.md#the-serving-bounds-of-an-owner)
states what each of them decides). Its `pages` is the
table's rule for a
zone of up to 800 volumes.

```json
{
  "format": 2,
  "state": "/var/lib/kestrike-reconciler",
  "region": "us-east-1",
  "table": "kestrike-store",
  "pages": 16,
  "writer": 900,
  "status_key": "/etc/kestrike-reconciler/status.key",
  "zone": 1,
  "name": "us-east-1a",
  "directory": "/etc/kestrike-reconciler/directory/directory.json",
  "report_period_us": 10000000,
  "owner": {
    "registrant_max": 8,
    "retry_max": 2,
    "window": 10000000,
    "report_deadline": 100000,
    "report_period": 1000000,
    "clock_error": 1000
  }
}
```

A case of `crates/kestrike-reconciler/tests/service.rs` runs `check` and
`init` over this example and the one of
[Directory file](#directory-file), with the three paths named below a
directory of its own.

Every other field of `ZoneConfig` in
`crates/kestrike/src/failover/zone_loop/config.rs` but `controller` and
`unfenced_exit` may be
given under its own name (`tick_us`, `loss_ticks`, `host_hold` as
`{"numerator": 1, "denominator": 4}`, and so on). An absent field takes the
owner default the constant of the same name states, an absent
`population_cap` is the directory's shard count when the service starts,
and an absent `debt_max_us` is the larger of its owner default, 900 s, and
three times the `detach_settle_us` in force. The service refuses to start
on a `debt_max_us` of zero, with
`zone configuration refused: Zero(DebtMaxUs)`, and on one at or below
`detach_settle_us`, with `zone configuration refused: DebtMax`.
Each `zone configuration refused:` line states, behind the name of the
first failed check, the requirement of that check: each field of it
between backquotes, as this file spells it, and each fixed bound by its
value. Neither half holds a number of the file: the two window refusals,
`Bounds(WindowTooShort)` and `WindowSettle`, state the relation that the
owners' `window` fails, `WindowSettle` with the fields to change behind
it, and print neither the window nor the bound or the settle time it was
held to. This guide quotes
such a line by its opening, up to the name of the check, wherever it
names one.

```text
zone configuration refused: Tick: `tick_us` must be at most `report_period_us`
zone configuration refused: WindowSettle: `owner.window` times 1226000 must be below `detach_settle_us` times 774000: raise `detach_settle_us`, or lower each owner's window and `owner.window` with it
zone configuration refused: Bounds(WindowTooShort): `owner.window` must be above the larger of `owner.report_period` and `owner.report_deadline`, plus `owner.report_deadline` plus `owner.clock_error`
```

A zero or an overflow of the owners' bounds prints its own refusal behind
`owner`, as
``zone configuration refused: Bounds(Zero(Window)): `owner` refused: Zero(Window)``.
A line that names `population_cap` beside a file with no such field
names the directory file's shard count, which an absent `population_cap`
takes.
The file takes no `controller` field and refuses one as an unknown field.
`ZoneConfig::controller` states whether a deploy controller serves the
loop. The service opens no deploy phase, so its loop runs with
`Controller::Absent`, which the service names where it builds the loop's
configuration: the loop reads no host as under a move while no
`ZoneLoop::open_deploy` reaches it. It refuses that open with `Unserved`
and from the refusal reads every host as under a move, so it gives no host
a new role and flips no replacement until it starts again. A zone that a
deploy controller served goes back to `Controller::Absent` only while the
controller's record holds no standing move. A loop under
`Controller::Serves` gives no host a new role and flips no replacement
until its controller has opened the deploy phase and rebuilt it from its
action log, its standing moves and the
whole last `ZoneLoop::handover` reading (SERVED in
`crates/kestrike/src/failover/zone_loop/deploy.rs`). The change that gives
the service a deploy controller adds the field to the file.
The file takes no `unfenced_exit` field and refuses one as an unknown
field. `ZoneConfig::unfenced_exit` holds an operator's release of one
step: the replacement of a generation that no session has fenced and
whose owner the loop reads lost (UNFENCED-EXIT in
`crates/kestrike/src/failover/loss.rs`). `ZoneConfig::defaults` leaves it
`None` and the service sets nothing over it, so the service's loop plans
no such replacement. A release is an `OperatorRelease`, which the
crate's tests alone construct. The step also needs a build that writes
receipt format 4, where this tree's builds write format 1, and a table
policy that grants the reconciler a write of coverage page 0.
`calls_per_tick` must be above `enroll_inflight_max` (the defaults are 8
and 4): the attach and detach requests leave one call of a tick to a volume
replacement that the survey reads able to send one, and the calls that
remain cover the enrollments in flight; the service refuses to start otherwise, with
`zone configuration refused: Calls`.
A `RecordAttach` step also answers `Wait(Budget)` with writes and calls
left: on the first tick that reads the shard's owner ready behind a tick
whose record step read it unready (`Wait(OwnerNotReady)`), the step clears
the slot's mark and writes nothing, since a slot under that mark holds no
unit of `enroll_inflight_max`. The next tick's plan can count the slot
again, and its attach record waits for a free unit and for the step's
other gates and budgets (`ZoneLoop::record` in
`crates/kestrike/src/failover/zone_loop/actuate.rs`).
Of the `attach_starts_per_window` new attach starts that one
`attach_window_us` admits (16 in 600 s by default), the shards whose named
standby the loop reads silent take at most half, rounded
up: such a shard gets a new start only while the window holds fewer starts
than that of shards the loop still reads silent, the tick's own starts
counted (`Zone::admit` in
`crates/kestrike/src/failover/zone_loop/plan.rs`). A shard whose successor
took the standby role leaves that count, so a zone whose standbys all stop
keeps the whole window while its successors wait, and the needs of a lost
host keep the other half beside shards whose successors never wait. A silent
shard that took a start orders behind every start that took none, so each
silent shard takes its turn, also at a window of one start.
The service reads the configuration file and the status key file once, at
its start: a change to either takes effect at the next start. A directory
change the loop admits applies at the next tick, a shard it adds included,
while an absent `population_cap` keeps the shard count of the directory read
at the start until the next start; the census admits no more members than
that cap, and the status's `cap_below` reports a shard count above it. The
row `census-cap-below-shards` then fires at the admitting tick, under a
configuration that holds no `population_cap` as under one that sets it
below the new count, and the run's line of that tick names the cap and,
under no `population_cap`, the start that takes the directory's count
([RB-census step 3](../runbooks/failover/RB-census.md#step-3-raise-the-cap)).

A field whose name ends in `_us` is a time in microseconds:
`"tick_us": 10000000` is 10 s. The four times of `owner` (`window`,
`report_deadline`, `report_period`, `clock_error`) share the owners'
serving-clock unit, microseconds in an owner's file, and the service checks
them among themselves and `window` against `detach_settle_us`, as the row
`owner` states. The
checks hold the times to each other and hold four of them to a bound:
`detach_settle_us` above 120 s plus `tick_us`, `report_period_us` above
3000000, three seconds, `enroll_stuck_us` above 63000000, 63 s, and
`tick_us` at 1000, one millisecond, or more. `stopped_dwell_us`,
`impaired_dwell_us`, `detach_settle_us` and `create_settle_us` each stay
below `standby_target_us`, so a settle time written in nanoseconds is
refused. A `tick_us` of 10, ten seconds written as a count of seconds, is
refused with `zone configuration refused: TickFloor`. A time written in
milliseconds can pass every check: a `tick_us` of 10000 is admitted as
10 ms. `init` prints one line of the times in force on standard output,
behind the line of the watermark it recorded, and `run` prints the same
line on standard error once its store table has opened, ahead of its first
tick. The line opens with the zone's number, its `name` and the `writer`, as
`zone=1 name=zz-fixture-1a writer=900;`, so that the journals of two hosts
can be compared ([Status output](#status-output)) and the name read against
the zone the file is meant for. It then states each `_us` field, a
default included, in
microseconds and in seconds, then the fresh, silent and fence windows the
loop derives, in the same form, then the two limits of the plan's
admission, `enroll_inflight_max` and `attach_starts_per_window`, as counts,
then `serves=<n> of <shards> shards inside standby_target_us`: the starts
that the start window admits inside the standby target, which is
`attach_starts_per_window` times the windows of `attach_window_us` that
begin inside `standby_target_us`, held to the count of shards that the
directory listed when the service loaded it, with no second read of the file,
then the four `owner` times in the owners'
unit, as the file gives them. For the fixture configuration of the crate's
tests:

```text
kestrike-reconciler: zone=1 name=zz-fixture-1a writer=900; times in force, in microseconds and in seconds: report_period_us=10000000 (10 s), tick_us=10000000 (10 s), stopped_dwell_us=300000000 (300 s), impaired_dwell_us=180000000 (180 s), attach_settle_us=30000000 (30 s), attach_stuck_us=900000000 (900 s), detach_settle_us=300000000 (300 s), debt_max_us=900000000 (900 s), enroll_stuck_us=300000000 (300 s), create_settle_us=300000000 (300 s), standby_target_us=600000000 (600 s), create_backoff_us=60000000 (60 s), create_backoff_max_us=600000000 (600 s), attach_window_us=600000000 (600 s); windows: fresh=30000000 (30 s), silent=60000000 (60 s), fence=900000000 (900 s); limits: enroll_inflight_max=4, attach_starts_per_window=16, serves=2 of 2 shards inside standby_target_us; owner, in the owners' unit: window=36, report_deadline=10, report_period=20, clock_error=5
```

Read the line after each change of the file: a time written in
milliseconds reads there as a thousandth of the time meant,
`tick_us=10000 (0.01 s)`. A refused `init` prints no such line, and
neither does a run that ends at its state directory, its watermark or its
store table.

Behind that line `run` prints the table its store client opened: the
`table` word, the endpoint of the `region` word and the `TableId` of the
`DescribeTable` reply, which is the client's namespace for the run. The
line ends with the state directory whose watermark the run holds that table
to:

```text
kestrike-reconciler: store table "kestrike-store" at dynamodb.zz-fixture-1.amazonaws.com: opened, TableId 07070707-0707-0707-0707-070707070707, state /var/lib/kestrike-reconciler
```

A run that opened its table names it in this line alone: the status
lines, `status.json` and the `watermark` hold neither the `table` word nor
the `TableId`. A run that ends ahead of the line of the times in force
prints no such line, and a start whose table failed to open names the
`table` word and the endpoint in its exit 1 line. Hold the line against
the line of the run before it in the journal. Another `table` word or
another endpoint is a change of the configuration file. Another `TableId`
under the same word and endpoint is another table under that name, one
made again ([State directory](#state-directory)) or restored
([Deployment](#deployment)). Another path behind `state` is a change of the
configuration file too, and the run read the marks of another service or of
an earlier time.

## Directory file

One JSON object, `"format": 2` or `"format": 3`, private to the service's
user (owner-only permissions), since it holds keys. It lists `version`,
`zone`, `zone_hold`, `host_roles_max`, `hosts` (`host`, `instance`,
`zone`, `partition`, `color`, `state` as `active`, `draining` or `retired`), `shards` (`shard`,
`layout`), `report_keys` and `request_keys` (each `host`, `key` as 64
lowercase hexadecimal digits): the report key and the planned-request key of
every listed host, and no other kind of key. A file of format 3 may also
hold `disks` ([the zone's local disks](#the-zones-local-disks)). A file of
format 1, which holds report keys alone, is refused by its format. Its
`zone` must be the configuration's. A shard's `layout` (`units`, `slots`,
`slot_units`, `entries`) is the layout of its standing volumes. A
replacement of a lost volume takes the layout that the lost volume's record
holds, which is the layout the shard's owner vets a volume against, and it
starts only while the directory states the same layout for the shard. Where
the two differ, the loop opens no receipt: its replace step ends each tick
with the alarm `Step(Layout(Tag { listed }))`, whose `listed` is the record's
layout, the tick counts it under `zones.events.errors.layout`, the shard's
row reads `Replacing` at `Open` with no blocker, and the shard stays on its
lost volume. Of the two the operator restates the directory's: a directory
file of a higher `version` whose `layout` of the shard is the `layout:` line
that `kestrike-record` prints for the lost volume. The same count rises, with
the same row, where the adapter's volume spec refuses the layout
(`Provider::admits`): the step asks the adapter ahead of its write credit and
of the receipt, and starts the replacement once the adapter
admits the layout. A shard that stands at either stop holds no receipt, and
the loop keeps its refusal: from the survey behind the first alarm on, the
shard's step takes no unit of `replacements_inflight_max`, so another shard's
replacement starts beside it, and the step raises the alarm on each tick, a
tick whose budgets are spent included. The step that finds its stop ended
clears it and starts no unheld receipt, since it holds no unit: the start
takes a unit on the next survey. A layout that can be created for no volume
is a third stop of the same kind, with the refusal of
`Layout::check_created`: the record's own layout and the directory's both
hold fewer than six delta blocks, and the edit that ends it is the
directory's. Beside another impaired volume the step writes the
receipt held under the layout it takes, the record's or, for a record whose
own layout can be created for no volume, the directory's, ahead of both
stops and whatever the adapter answers for it, so the shard
reads `ReplacementHeld` and no create leaves ahead of the operator's
release ([RB-correlated-hold](../runbooks/failover/RB-correlated-hold.md)).
The load holds each layout to the
floor of a recorded layout and no further: it does not check that a volume of
the layout can be created. A layout can be created where its delta region,
`units` less 9 and less `slots` times `slot_units`, holds 6 blocks or more,
the fewest over which any suffix bounds are admitted, and its prefix fits a
volume. The load reads no owner's suffix bounds either: an owner's bounds need
a region at or above their step and above their margin. A shard whose layout passes the floor and cannot be
created starts and serves. Where its active volume is then lost, the loop
makes no replacement: its replace step ends each tick with the alarm
`Step(Layout(TooFewDeltaBlocks { units, least }))`, or the layout's other
refusal, the tick counts it under `zones.events.errors.layout`, and the shard
stays on its lost volume. The record's own layout can be created for no
volume there, so for such a shard alone the replacement takes the layout the
directory states: the operator restates the shard's `layout` in a
directory file of a higher `version`, once the owner's plan is changed with
it, and `install` puts it in place. The directory checks of
`zone_loop::directory` apply. An error about the file quotes none of its
text: a parse error names the line and column, and for a missing or repeated
field its name, so an unknown field is refused by its line and column; a
value error names the field and its host or shard number. A shape error
that could quote the file reads as its kind, `an unknown field`,
`an unknown variant`, `a value of the wrong type` or
`a value its field does not take`, then ` at line L column C`. A key that
is not 64 lowercase hexadecimal digits reads
`the report key of host N: expected 64 lowercase hexadecimal digits`, or
`the request key` so. A listing refusal reads `refused: `, the check's
name and the condition it refuses, as
`refused: MissingKey(Host(12)): host 12 lacks a report key or a request key`.

A shard's `layout` is the layout of the shard's volumes: the `units`,
`slots`, `slot_units` and `entries` of its owner's plan, which
`kestrike-inspect plan` prints on its line `layout` for the owner's
`volume_bytes`, `keys_max` and `object_bytes`, under the owner's
`engine_bytes` where its file states one and under its volume's two rates
where its file states them. For an owner of kind `nvme` or `hdd` give
`--kind` with that word: the line is of an `ebs` volume without it, and
`units` hold the delta region of the kind
([The delta region of a volume](../sizing.md#the-delta-region-of-a-volume)).
For 1,000,000 keys of 1,024 bytes on 64 GiB the line gives 114,652 units with
16,387 delta blocks for `ebs`, 360,412 with 262,147 for `nvme` and 163,804 with
65,539 for `hdd`. A volume
record of such an owner made from the `ebs` line starts as well, on that line's region,
and its start can print no line of it. In two runs of another session an owner
of 10,004,096 keys under 1,000 changes a second published each 11.62 s on
16,387 delta blocks and each 53.29 s on 65,539. For a volume whose record
stands, take the record's `layout:` line
(`kestrike-record 'volume#<volume id>'`). A start whose plan does not lay
out its volume's record ends refused, and its line names the record's layout
and then the plan's. Every host that owns the volume or
stands by for it states the same `engine_bytes`: a standby whose file omits
the key refuses a sizing past the default at its plan, ahead of the volume.
A build from before the key refuses a file that states it. So on a wave the
line is added on each of those hosts just ahead of its restart onto the
target ([RB-wave](../runbooks/failover/RB-wave.md) step 1), and on a
rollback to such a build it is taken out just ahead of the host's restart
([RB-rollback](../runbooks/failover/RB-rollback.md) step 1).

`host_roles_max` is the most roles one host holds, its owned shards and its
standby entries together. Each role is a process with a dataplane network
interface and a polling CPU of its own, an attachment of its shard's volume
and its own memory, and the loop counts roles and reads none of the four.
Set the value no higher than each of them allows on the host: the network
interfaces of the instance type less the one the host keeps for itself, its
CPUs less one for the roles' helpers, its volume attachments and its memory
([Sizing a zone](../sizing.md#what-each-owner-and-each-standby-takes)).
The device commands and the bytes a second that the instance type passes to
its volumes bound the value as well, over what one owner asks of its
volume, which the same section states.
A directory that states more than 10 needs `standbys_per_host_max` in the
service's configuration file raised to the same value. The loop gives a host
that replaced another no shard to own, so at the default of 10 standbys the
rest of that host's roles stay empty.

A whole file follows, this guide's one example of it: a zone's first
file, of two hosts and two shards. Each entry of `hosts`, `shards`,
`report_keys` and `request_keys` is an object, and so is a shard's
`layout`: an array in the place of one is refused as
`a value of the wrong type`. The file states its nine fields ahead of
`disks`, a host's six, a shard's two, a layout's four and a key entry's
two, and a file that lacks one of them is refused with `missing field`
and the field's name. A zone's first file takes any `version`, and each
later file a higher one, so the example starts at 1. It states `format`
2, since it lists no `disks`.

```json
{
  "format": 2,
  "version": 1,
  "zone": 1,
  "zone_hold": false,
  "host_roles_max": 10,
  "hosts": [
    { "host": 11, "instance": "i-0123456789abcdef0", "zone": 1, "partition": 1, "color": 0, "state": "active" },
    { "host": 12, "instance": "i-0123456789abcdef1", "zone": 1, "partition": 2, "color": 1, "state": "active" }
  ],
  "shards": [
    { "shard": 1, "layout": { "units": 64, "slots": 3, "slot_units": 3, "entries": 64 } },
    { "shard": 2, "layout": { "units": 64, "slots": 3, "slot_units": 3, "entries": 64 } }
  ],
  "report_keys": [
    { "host": 11, "key": "1111111111111111111111111111111111111111111111111111111111111111" },
    { "host": 12, "key": "1212121212121212121212121212121212121212121212121212121212121212" }
  ],
  "request_keys": [
    { "host": 11, "key": "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1" },
    { "host": 12, "key": "a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2" }
  ]
}
```

The example's keys are digits that pass the check and no keys of a
deployment, and its layouts and its `host_roles_max` are no values of one
either: a deployment takes each shard's `layout` from its owner's plan and
`host_roles_max` from its hosts, as the two paragraphs ahead of the
example state. Neither `check` nor `install` reads the store, so a layout
copied from the example passes both. Over this file as the candidate,
with no file at the
configured path, `check` exits 0 and prints a line that opens, behind
`candidate <path>: ` and `zone 1; `,
`no directory file stands at /etc/kestrike-reconciler/directory/directory.json, so the candidate is compared with no earlier directory and passes the directory file's checks: version 1; zone_hold false; host_roles_max 10;`
and goes on with each host, the SHA-256 of each of its two keys among its
values, and each shard with its layout; a second line gives the SHA-256
of the candidate's bytes. `install` prints the first line again and then
its own, which ends `; no file stood there before`.

`shards` lists this zone's shards alone. A row holds a shard's number and
its layout and names no zone, so the load holds no row to the zone: a file
that keeps the rows of another zone, as one made from that zone's file
does, loads, and no line of the start names it. Where the live entries that
those rows' records hold bind no host of this zone, and no other listed row
binds one, the loop holds every step and one line names the table
([State directory](#state-directory)). Beside one row of this zone's own no
line comes, and the sign stands in `status.json`. `part.volumes.unknown` counts each such row on
every tick while `complete.volumes` reads true, since the zone's volume
listing shows no volume that the records of the row's shard name, and the
ticket `volume-unjudged` fires at the thirty-sixth such status in a row. A lost
volume of this zone that no listed row's records name counts under
`part.unnamed_volumes` and raises the ticket `volume-unnamed` at its third
status, where a row of its own shard would page `volume-lost`.

`part.volumes.unknown` also counts a volume of this zone that the
tick's complete listing leaves out, as it does a deleted volume, or shows
in a state other than `error` with no status value: the status
`insufficient-data`, or no row in the status listing. It counts so each
volume that the tick's loss judgements read, once: a read shard's active
volume, the spare its record names, the volume that its receipt of a later
generation records as created, and, on a tick whose judgements look it up,
a listed volume with no status value that no read record names, each
while its own record reads short of retired. The loop gives such
a volume no health. The row of an active volume's shard reads as it does
over an available volume, and no line of the tick names the volume. The
ticket `volume-unjudged`
fires once the count stands above zero on 36 statuses in a row. At the
default tick of 10 s that is 6 minutes, one more than the 5 minutes between
two of EC2's volume status checks, so one new volume's wait for its first
check raises none by itself, a replacement's created volume among them,
which counts from the first tick whose loss judgements read it. Three things
can bring the run to 36:
six failed listings directly around the wait, a second volume whose wait
overlaps the first one's, and a shard record that no tick reads, beside
which no status ends the run. At a tick under 8.4 s the 5 minutes alone
are 36 statuses. A status whose volume listing failed counts every read
shard's volume and counts toward the row, so a listing that fails now and
then ends no run. A listing that fails on 36 statuses in a row raises the
row beside `volumes-unread`, which came at the sixth: read the count from a
document that prints `complete.volumes` true. The count takes the volumes
of the shards a tick read, so the row guards on `complete.store`: a status
that prints it false counts where it counts a volume and is skipped
otherwise. A
volume in state `error` reads by its state under every status: impaired
on its first complete listing and lost from the `loss_ticks`-th in a row,
the second by default, where
`volume-lost` pages. A lost volume that is deleted leaves the lost count
on the first complete listing that omits it, which stops the firing of
`volume-lost`, and counts here from then on while its shard's record
names it.

A host's `instance` is the instance that holds the host's volume
attachments. The zone loop's gated actuation, which only test builds and a
lab build construct a gate for, binds a volume's attach entries to it: the
standby attach record gives each live attach entry that names no instance,
the owner's first attach among them, the instance the directory lists for
the entry's host. Where the volume's attachment listing shows an instance
that no attach or ended entry of the volume record binds once its live
entries hold their instances, and that the directory lists for no host
whose newest entry is an attach or ended entry that names no instance, the
plan gives the
shard's census slot no in-flight unit and no attach record, and a record
step that meets the same state over a record that moved behind its survey
waits `RowUnlisted` with no store write (BIND-LISTED in
`crates/kestrike/src/failover/reconcile.rs`): the listed instance may be the
host's own attachment under a row that names another instance, or an
attachment that the volume record binds for no host while the host's own
attachment has ended, or the attachment of a machine that no entry and no
row names. Which instance the host runs
on is stated by the host's own report, which can refuse a row (BIND-STATED,
below).
The standby attach record then leaves the entry unbound, the slot keeps its
census place, and each
later survey judges its own record and listing: the slot asks for a unit
again on the first one that admits the binding. A slot that still needs its
first record takes its unit and its record step by one answer
(`Zone::records_next`): its host's report, where the survey holds one, shows an era at the floor or
later, the survey reads the volume's listing and finds the host's instance
omitted, the host stands under no move, and the record is admitted. A slot
whose host's instance an attach or ended entry already binds is parked the
same way, and so is a slot whose full record holds no gone entry that the
write may remove. A slot whose host the directory lists in no row skips
that answer, since no row gives that host an instance to look for; the
slot's other conditions and the in-flight limit decide its unit as for any
slot. The write removes entries by one function (`shed_of`),
among the removable gone entries whose instance the listing omits or a live
entry binds: the smallest set whose removal leaves the record a row for
each mark the takeover fence owes (FENCE-ROOM), so a record below the
entry cap can lose an entry and a full record more than one, and a record
that has the room loses none. Among sets of one size an entry whose removal
closes its host leaves last, then the one gone entry by which a relisted
instance of another host is detached, then the entries in record order.
Where no set leaves the room the record is written with one entry removed
at the cap and none below it, and the owner's `End` then waits at the
entry cap: once the standby's nomination stands, each tick's outcomes read
`Alarm(EntryCap)` on that `End`. Before the nomination the shard's row
names the state: it reads `Protected` with the blocker `AttachClosed` and
`closed: EntryCap` on every survey that reads the volume's listing and
finds no row for an owed mark while the owner's attach is live, and the
status counts it under `attach-closed`. Where the owner reads lost and
its standby's possible probers span fewer partitions than a quorum
counts, the row keeps `SelfSuspect` or `QuorumUnreachable`, shows
`closed: EntryCap` alone, and the status counts nothing under
`attach-closed` for it, so no ticket opens. The plan reads no report for
this check, so a parked slot stays parked while the survey holds no report
of its host. A start passes over a host that needs a new attach entry and
whose instance an attach or ended entry binds; a host that holds its own
live attach stays a candidate. On a record with no spare row for the new
entry and one mark of each attach or ended entry, a start ranks a host
whose first record is written with the room ahead of one whose record
takes the last row, and that one ahead of one whose record the plan parks;
it excludes none of them. The capacity end frees an attach only where the
record with that attach ended admits the first record of the host it
serves (`Zone::parks`), and it reads the ended entry's own binding and
listed instance as released where that release is admitted. The
record step and the end below read the survey's listing with the
attachment IDs that the steps of their tick read behind the survey; the
takeover fence's end of an owner's unbound entry reads the newest listing
its call holds. The end of an unbound
entry is a separate write under the same rule: where such an entry of a
host outside the shard's roles grows stuck, its end binds the host's
directory instance (`Reconciler::end_attach_bound`), and the detach behind
it goes to that instance. That write asks its own function (`end_refused`)
of the volume record it read, every row of the directory and the tick's
listing of the volume.

The first standby record is refused in two cases (`bind_listed`):

1. The record has an unbound live entry to bind, and the listing shows an
   instance that the check counts for no entry. A record with no entry to
   bind asks nothing.
2. The rows cannot fill the record, and the listing shows an instance that
   no stored attach or ended entry binds. The rows cannot fill it where an
   unbound live entry has no single row, where two entries would take one
   instance, or where a row gives an unbound entry an instance that is
   another host's: the rows also give it to a host whose newest entry is an
   attach or ended entry that names no instance, or a gone entry of another
   host binds it and the listing shows it. An empty listing refuses nothing.

A gone entry's claim is the one refusal that a report lifts (BIND-STATED,
below). Where the fresh report of the entry's own host states the row's
instance, the instance is that host's and the gone entry is history: an
instance that carried another host's name before, or an older wrong
binding. The first record, the end and the fenced end then bind it
(`of_another`). The statement lifts that clause alone. An instance that the
listing shows and nothing accounts for, and a row that gives the instance
to a second host whose newest entry names none, refuse as before, and the
statement confers no ownership: the row binds, checked by the listing.

The end of an unbound entry is refused in two cases (`end_refused`):

1. The listing shows an instance that no attach or ended entry binds and
   that no row gives a host whose newest entry is an attach or ended entry
   that names no instance. This holds whether or not the listing shows the
   instance of the entry that ends.
2. The rows give the entry's instance to another host whose newest entry is
   an attach or ended entry that names no instance: a live unbound entry's
   host, or the host of an older ended or format-2 entry. One of the two
   rows is then wrong. The same holds where a gone entry of another host
   binds the instance and the listing shows it: the listed attachment can be
   that host's or the ending host's own. The loop plans a detach of such an
   instance only for a host outside the owner's and the named standby's
   roles, and only where no attach or ended entry binds the instance and no
   row gives it to another host whose newest entry binds none and that
   holds a live attach entry or a recorded pair in the volume record
   (`relist_ready`). The row of the entry that ends gives it to such a host
   here, so the loop detaches nothing, and the end stays refused until that
   row is corrected, the instance leaves the listing, or that host's
   own fresh report decides between the two refusals. Where it states the
   row's instance, the gone entry's claim falls, as above. Where it states
   another instance, its row holds nothing and the relisted instance is
   detached as the gone entry's, unless a report holds that instance, as
   the next paragraph states. Where it states nothing, both refusals
   stand, and the outcomes name the parked first record on every tick, as
   below.

A report also holds a detach (`lookup_holds`). Where a host that is
live in the record, or whose pair the record holds, states an instance, no
detach of that instance goes out for another host's entry, whatever the
rows name and whatever that host's own entry binds. This holds the
relisted detach of a gone entry (`Reconciler::relisted`), the detach of an
ended entry (`Reconciler::detachable`) and, for an owner's entry that binds
its instance, the takeover fence's guard (`Reconciler::deposition` and the
fenced end). Each refuses `Conflict`. A report of a host with no entry in the record holds
nothing, and neither does the report of the entry's own host. A
contradicted row gives up its hold of a relisted instance under a fresh
report of its own host, and only where no such statement stands.

The hold reads the host's last statement, whatever its age
(`ReportMemory::last_stated`, `HostView::last_stated`), where the refusal
of a binding reads the fresh one. Both are questions of the one memory of
reports. A wrong refusal of a binding costs a standby for one fresh
window. A hold costs a leftover attachment, and a detach that should have
been held costs a running host its disk. The hold ends when a later
accepted report of the host states another instance or none, when the
directory lists the host retired, or when the directory omits it. The
memory is the loop's own: a restarted loop holds what the host's report
source then serves, since it reads the last sealed report as its first.
While the hold stands, the outcomes name it on every tick. An owner's held
`End` or `Detach`, and the held `Detach` of another host's ended or gone
entry whose instance the listing shows, stand in `Plan::refused` and read
`Alarm(Binding)`. The held `Detach` of a displaced host's ended entry is
also the step that host waits for (`Plan::awaited`), so it reads
`Alarm(Fence)` from the fence's bound on (`ZoneLoop::overdue_steps`). The hold is on the
detach alone. The gone mark of an ended entry and the owner's mark remove
no attachment: once the listing omits the instance, each goes behind its
two settled listings whatever a last statement says (`Zone::unwinds`,
`Zone::fence`, `ZoneLoop::release_attach`, `ZoneLoop::mark`). The fenced
end asks its hold of the same last statements that its deposition read,
and its other questions of the fresh ones (`Reconciler::end_deposed`).
The hold covers the
reports that the loop accepted in the survey its step acts on. A report
sealed behind that survey is read on the next one, and a detach request
carries no condition on reports, so a reread ahead of the request would
narrow that window and leave it open.

The takeover fence's end of a displaced host's unbound entry
(`Reconciler::end_deposed`) asks case 2 alone, of the instance its caller's
lookup names for that host, on the volume record it reads and the listing
it is given. It returns `RowUnlisted` and writes nothing. The plan asks the
same function of the survey's record (`Zone::fences`) and names that end in
`Plan::refused`, and the loop reads `Alarm(Binding)` on it either way.
That end asks case 2 of the unbound standby's row as well
(`reconcile::standby_listed`). An instance that case 2 gives another host is
not the standby's: the end returns `Stale` while the listing shows the
instance it would end, and the plan keeps the end back.

Where another attach or ended entry already binds the row's instance, the end
returns `Conflict` and writes nothing, as it did before the listing's check,
and the plan refuses that end by the same line.

An instance that the listing omits refuses neither write, whichever entry
binds it or would bind it. A host that terminated leaves its row's instance
out of the listing, and the loop ends no unbound entry of the owner, of the
named standby or of an enrolled host, so a write that waited on such an
entry would wait for good. Two stuck entries end in either order. Two rows
that name different instances for one host account for no listed instance.

Where every row and every binding is true and the listing shows no
attachment of an unknown machine, which is an instance that no attach or
ended entry binds and that no row gives a host whose newest entry is an
attach or ended entry that names no instance, no end and no first record is
refused. A gone entry binds no instance for this rule, so the listed
instance of a gone entry holds both writes until it leaves the listing. The
loop plans its detach again (DETACH-RELISTED) under the conditions of case 2
above. Where a row gives the instance to a host with a live attach entry
that binds none, both writes and that detach wait on each other.
`Alarm(Binding)` on an `End` names the host whose row gives the instance. A
held first record names the slot's host, or has no step where the slot is
parked, and names no row: find the row among the hosts whose live entries in
the volume record bind no instance, the owner and the named standby among
them, for which the loop plans no `End`. Read that row against a source
other than the directory and the listing. A wrong row takes a corrected
directory, as the paragraph on one below states. Under a row that the source
shows true, the listed attachment is that host's own and the gone entry's
instance shows no present holder: detach nothing by hand, and escalate with
the volume record, the rows and the listing; the refusal ends when the
instance leaves the listing. Where
exactly one row is wrong, no end and no first record binds an entry by it
while the listing can show the row wrong: the row names another entry's
instance, or the listing shows the host's own. A wrong row that names an
instance no host holds, of a host whose own instance the listing omits, binds
an instance that holds no attachment.

The listing shows a contradiction with the rows. It does not prove which
host an instance belongs to: rows that exchange the instances of two hosts
pass while the listing shows both, and so do two wrong facts that name only
listed or unattached instances. With the owner's row or binding on an
unattached instance and a stuck host's row on the owner's attached one, the
stuck host's end detaches the owner's attachment. The slot is then free, and
in the zone double the loop names the next standby and the shard reads
`Protected` again within twenty ticks with no change of the directory. A
fresh report of the owner, or of the stuck host, refuses that end
(BIND-STATED, below).

The host's own report is a second check on a row, and it can only refuse
(BIND-STATED, `bind_stated` and `misstated` in
`crates/kestrike/src/failover/reconcile.rs`). A host report states the
instance that its writer read for itself in its boot: the kernel's DMI text
that the binder stamps its records with (`shown_instance` in
`crates/kestrike/src/failover/report/headroom.rs`). A host that cannot read
that text, or reads a text that is no instance ID, states none. The loop
gives an unbound entry the instance of the directory's row only where no
fresh report of that host states another instance. A report refuses a row
and admits none: the check against the listing (BIND-LISTED) applies whether
a report agrees or not. It lifts one refusal of that check and no other,
the claim of another host's gone entry on an instance that the entry's own
host states, as above. A host with no fresh report that states an instance
is judged by the listing alone. A fresh report of another host that states
the row's instance refuses the row as well, since one instance runs one
host and one of the two is then misnamed.

A statement stands from the loop time at which its report became the
loop's held report of the host, for one fresh window (`fresh_periods`
report periods) of answered reads (`ReportMemory::stated` in
`crates/kestrike/src/failover/zone_loop/evidence.rs`). So the first report
a loop reads of a host refuses a row on the tick that reads it, and
repeated reads of one stored report keep its first receipt time: a report
that a dead host left behind delays a binding by one fresh window at most.
The age counts each read that the report source answers: a read that
returns the held report again, a read that finds no report, and a read
whose bytes the reader refuses, under another key's tag, of another schema
or at an earlier sequence of the boot (`ReportMemory::refused`). A host
whose newer reports the reader refuses therefore keeps its last statement
for one fresh window and no longer. A failed read of the report source
keeps a statement in force, and a statement that expired ahead of the
failure stays expired. A host whose report key changes keeps its last
statement for one fresh window, or until its first accepted report under
the new key, and a further change of the key inside that window keeps it
as well. A mismatch that an earlier boot stated refuses a correct row
until the host's next report and no longer.

A row that a statement contradicts also accounts for no listed instance.
Both writers ask the listing a second time over the rows that no statement
contradicts, and refuse `RowMismatch` where that second answer refuses.
This costs one true state: where an older row is true for a listed
attachment and its host has since moved to another instance, the write
waits until that attachment detaches or the statement expires.

Both writers ask the rule behind the listing's checks and ahead of the
store write, so it changes no answer
of BIND-LISTED. At the first record it also stands ahead of a full
record's shed conflict, and at both writers ahead of the successor rule's
refusal of an instance that another entry binds. The first standby record
asks it of the candidate's own row
and of each row that fills an unbound live entry, and refuses
`RowMismatch` with no store write. The plan parks the slot as it does for
`RowUnlisted`. A parked first record takes no step, and on every tick
outside warm-up on which the shard row shows no other blocker the outcomes
name it on a `RecordAttach` of the slot's
host: `Alarm(Binding)` where the listing refuses the record or an entry
binds the host's instance (`Plan::parked`), and `Alarm(RowMismatch)` where
a statement refuses it (`Plan::mismatched`). The plan asks the statement of
the candidate's row ahead of the full record's shed and of an entry that
binds the host's instance, as the writer does, so a record that both
refuse reads `Alarm(RowMismatch)` (`Zone::parks`). While a planned transfer of the
shard to another host is in flight, the plan keeps that record back and
names it in neither list, so those ticks read no alarm on it. A record step that meets the state over a record that
moved behind its survey waits `RowMismatch` and returns its write. A host
whose own row a statement contradicts takes no new reservation
(`Zone::opens`): the plan passes over it for another host, a slot already
reserved on it keeps its host and parks its first record in
`Plan::mismatched`, so each tick reads `Alarm(RowMismatch)` on its
`RecordAttach` while the shard's row reads `NoEligibleHost`, the blocker
that the published status carries (`Zone::enroll`). The slot keeps that
host until its clock passes `attach_stuck_us`, when the plan passes that host
over for the shard (`ZoneLoop::slots`) and gives the slot to another host that
passes its checks, where the zone holds one, which the shard then names its
standby. The slot's earlier
checks stand first: a slot host whose instance the listing shows, or whose
report's era is below `MIN_ERA`, reads `NoEligibleHost` with no line
(`Zone::vacant`), and a record that the listing refuses as well reads
`Alarm(Binding)` with no blocker (`Plan::parked`), since one function
names the cause in the order in which the record's writer asks
(`Zone::unlisted`). Where the record that the first record would leave
holds no row for the ended owner's mark, and no earlier cause parks it, the
shard's row carries `closed` `EntryCap` beside that line (`Parked::Capped`).
A slot host that displaces a live named standby keeps
the held record and its line. A recorded
slot host whose report comes to contradict its row takes no attach
request, its `Attach` step reading `Alarm(RowMismatch)`
(`ZoneLoop::attach`). Its entry then counts as one that takes no request
(`ZoneLoop::stuck`): it ages from the first survey that reads the
contradiction, the plan ends it `attach_stuck_us` later, and the slot
moves to another host, also while every read of the host's report source
fails behind the statement. The plan
ends no other host's
attach to make room for a first record that the rule refuses
(`Zone::crowded`). The plan asks the statements of the candidate's row and
of each row that fills a live entry recorded without an instance on their
own (`bind_misstated`), so it holds that end also where the listing refuses
the record first; a first record that the listing alone refuses holds no
capacity end, as before. The plan reads the statements once a survey into
an index by host and by instance (`Stated` in
`crates/kestrike/src/failover/zone_loop/plan.rs`), so the question of one
candidate reads the statements of one host and of one instance. The end
of an unbound entry asks it of the row of the entry's host: the plan holds
no `End` step, and each tick outside warm-up reads `Alarm(RowMismatch)` on
an `End` of that host, apart from the `Alarm(Binding)` of the older causes.
The status counts a step's `RowMismatch` under
`zones.events.errors.conflict`.

A mismatch means one of two things. The directory's row names an instance
the host does not run on, or the host's report key stands on another
machine, whose agent seals reports under that host's name. Compare the
`instance` of the host's report with the row in the directory file, and
verify on the control plane which machine is the host. A wrong row takes a
corrected directory in a restarted process, as above. A key on another
machine is removed from that machine; the refusal ends with the next report
that the host itself seals, or once the other machine's last report is
older than the fresh window.

What the rule leaves: a host whose reports stop is judged by the listing
alone once its statement has expired, so the two wrong facts above bind
again once every host that could refuse them is silent, while its last
statement still holds each detach of the instance it named and still gives
the loss fence its sighting of that instance. The loop reads the
reports of its own zone's hosts alone, so a row of a host that the
directory places in another zone is judged by the listing alone. A report
states what its writer read, so a key on another machine refuses a true
row while that machine reports. An agent takes its instance once, at its
start, so a read that fails there leaves its reports with no statement
until the agent starts again.

The takeover fence asks the rule at its end and at its mark. The end of a
deposed owner asks it of the owner's own row before it binds an owner's
unbound entry, and it asks the listing a second time over the rows that no
statement contradicts (`fence_misstated`), whether or not the end binds:
the plan holds a vetoed end in `Plan::mismatched` (`Zone::fences`), and
`Reconciler::end_deposed` takes the statements and refuses `RowMismatch`
with no write, which the step reads as an alarm (`ZoneLoop::end`). The
mark (`Reconciler::mark_deposed`) asks the same second question of each of
its two listings and of the newest one it reads, and refuses `RowMismatch` with no write: the release step
alarms `RowMismatch`, returns its write to the tick, drops its kept listing and starts its pair of
listings again. The plan asks the listing's question a third time for a host
outside the owner and standby roles whose end or mark the fence waits for:
while the listing omits the instance of that host's ended entry and
`fence_misstated` holds, its `ReleaseAttach` stands in `Plan::mismatched` and
reads `Alarm(RowMismatch)` (`Zone::unwinds`). This costs the true state that the two other writers pay
for: an older row that is true for a listed attachment whose host has
since moved holds the fence until that attachment detaches or the
statement expires. While the refusal holds the end, each tick outside
warm-up reads `Alarm(RowMismatch)` on the owner's `End`, and from the
fence's bound on (`fence_us` behind the first survey that awaited the
end, `ZoneLoop::overdue_steps`) the same `End` reads `Alarm(Fence)` as well.
While it holds the mark, the release step reads `Alarm(RowMismatch)` at
each attempt, a settle time and one tick apart, and `Alarm(Fence)` on its
waits from the fence's bound on. An owner's entry that binds no instance beside an
enrolled standby comes only from a record of the older form.

The fenced end proves the standby attached before it ends the owner
(`standby_listed`): the listing shows the instance that the standby's
entry binds or, for an entry that binds none, the instance that the
standby's own fresh report states, and with no such report the instance of
its row where no report of another host states that instance. A row that
a report contradicts proves nothing. Where the standby states an instance
that the listing shows, the end asks nothing of the row. It still refuses
`Conflict` there where a host's latest entry binds that instance and stands
ended behind its mark (`set_barred` in
`crates/kestrike/src/failover/reconcile.rs`), since the listed attachment
can be that host's. Where the row
alone would prove the standby attached, `Reconciler::end_deposed` refuses
`RowMismatch` with no write, and the plan holds the owner's `End` in
`Plan::mismatched`.

The loss flip's fence asks the rule of the rows it would act on. Its
witness (`Reconciler::displacement`) looks up the row of each attach or
ended entry of the displaced record that binds no instance. A row that a
fresh report contradicts binds nothing in the witness
(`contradicted_rows`), so no detach takes its instance. The fence refuses
`RowMismatch` in two cases. In the first, the contradicted row is that of
its host's live attach, whose looked-up instance the flip's mark would
write; `Reconciler::displacement` and `Reconciler::flip_to` refuse that
case themselves. In the second, a listing of the displaced volume shows
the contradicted row's instance, so that a detach of it would be due
(`Displacement::contradicted`). A contradicted row of an ended entry whose
instance no listing shows refuses nothing.

The loop asks both behind the fence's clock and its point listing
(`ZoneLoop::fence`). The first tick on which the fence is refused makes
the shard's fence and starts its clock. Each such tick reads the displaced
volume's listing in its own call, and a tick that sights an instance of
the witness or of a contradicted row writes the barrier. The `Replace`
step reads `Alarm(RowMismatch)` on every such tick and sends no detach.
From the bound of the attempt's loss stage or of the standing fence on,
the same tick reads `Alarm(Fence)` on the step as well. A refused step
needs no unit of the tick's budgets: it keeps no call from the attach and
detach steps and runs on a tick whose budgets are spent
(`ZoneLoop::free`).

What the fence certifies stands under a contradicted row. The flip commits
over two settled listings that are empty (`fenced`), and a listed instance
that neither the witness binds nor a contradicted row names alarms
`Foreign` and stops every detach of that listing. The witness also holds
the instance that each host of a contradicted row states
(`Displacement::stated`): a sighting of it writes the barrier as a
sighting of the witness's own instances does, so a flip parked at its
commit fails its condition. No detach takes that instance by the
statement alone; where another entry of the displaced record binds it,
the fence's detach of that entry takes it. The loop counts a
third sighting from the survey's own statements (`reclaim::sights`): a
listed instance that a report gives to a host with an attach, ended or
gone entry in the displaced record, whatever that entry binds. The
statement is the host's fresh one or, behind the fresh window, its last
one, so a host that went silent with its volume still gives the sighting,
and a host that left a detach marker alone gives none. The loop writes the
barrier for it as for the two others, also on a tick that reads no record
of the shard and so asks the fence's kept witness
(`ZoneLoop::unread_bar`). A loop that keeps no witness and whose survey
read the census reads the shard
record, the receipt and the displaced record there, with no read of the
spare's record, and writes the shard record back where the tick sights
that witness (`Reconciler::pending_witness`). Where the tick lists nothing
on the shard's active volume, that loop reads the shard record and, where
it names a spare, the receipt, and no further record. Where the receipt
reads held with that spare recorded as created, the loop writes the hold's
barrier once for the receipt's attempt (`Reconciler::latch`), listing or
none: the hold stops a detach and a flip and leaves the shard record's
write-back to run. The fence also keeps the
instances that an earlier witness of the same shard version bound, so a
relisting by an instance whose gone entry a flip's mark shed from a full
record still writes the barrier while that flip's commit can land
(`ZoneLoop::fence_sights`). It keeps the hosts of that earlier witness as
well, so the statement of a host whose only entry such a mark shed still
gives the sighting. Both count for the shard version they were kept for
and for no later one. The loop keeps them in memory: a loop that starts
behind such a mark reads its first witness there and holds no binding
that the mark shed, so that instance's relisting gives it no sighting. The
write-back behind a refused barrier writes
nothing where the shard record names another active volume than the
displaced one (`Reconciler::hold_barrier`). One barrier stands for one
sighting. A barrier that no detach follows, one for a statement, for an
earlier witness's instance, for a contradicted row, on a wait, behind the
tick's steps or from a loop with no witness, is written where the shard
record holds another version than the one this loop's last barrier left,
or the tick lists other entries on the displaced volume than that barrier's
tick did, or a survey between the two listed other entries or none, or
stood `detach_settle_us` or more behind the survey ahead of it, or that
barrier's own write lies `detach_settle_us` less three times `tick_us` or
more behind the clock's reading at the decision (`ZoneLoop::bar_stands`,
`ZoneLoop::bar_left`). While the same entries stand listed on each
survey, the version stands and the write lies inside that span, the loop
writes neither record again: a flip parked ahead of that barrier has lost
its condition, and a flip made behind it needs two clean listings of its
own. The span counts from the write and no sighting renews it. The write
is dated by the reading that the loop took ahead of it and keeps the time
of its survey beside that reading. The loop judges
the span by a reading of its clock at each reuse of the barrier, behind
every read ahead of that reuse, for a listing of the survey and for a
fresh one alike. A clock that reads no value, reads below an earlier
reading of the actuation or reads at or past the tick's end reuses no
barrier for the rest of the actuation. A listing
that changed and came back between two surveys reads as the same entries,
and a flip's first clean listing can fall into that gap. A reuse asks the
span twice: the tick's survey lies less than the span behind the survey of
the barrier's write, and the reading at the reuse lies less than the span
behind the reading that dated the write. So while the loop surveys once a
tick, the surveys of two writes over one standing sighting lie at most the
span and one tick apart, whatever the time into its tick at which the loop
decides, and the barrier that the next sighting behind the span writes
falls between that listing and one `detach_settle_us` behind it, which
leaves two ticks for a late survey. A loop whose surveys fall
further apart than that writes on its next sighting, which can lie behind
the second listing, and an instance that no listing of the loop shows takes
no barrier from it. The barrier of a fence step
whose listing shows instances that the witness binds and none beside them,
and the one owed behind a detach's return, are written on each such step.
Where no entry of the displaced record accounts
for the instance, the step alarms `Foreign` and sends no detach of it;
where an entry binds it, the step goes the listed instance's road, with its
detach. So the instance that a displaced
host states stands in no listing of the displaced volume when the flip
commits. The refusal ends when the host's report states its row's
instance, when the listed instance of a contradicted row detaches, when a
restarted process reads a corrected directory, or when the statement
expires.

The same step takes the replacement's attaching host by its row. The plan
gives a replacement to no host whose fresh report contradicts its row
(`Zone::replacement_host`). Where the report of a host whose attach event
the replacement's record holds contradicts its row, the step reads
`Alarm(RowMismatch)` ahead of the attach request and the naming, and for a
named spare the flip's fence refuses as above, with its clock and its
listing. Such a step needs no unit of the tick's budgets either
(`ZoneLoop::free`), and the listing check of the replacement by a
contradicted row latches no rejection (`actuate::row_check`), so the loop
retires no replacement by a row that a report contradicts. The two barrier
roads take their witness with the survey's statements, so that they sight
a contradicted row's instance and a stated one, and each asks the survey's
statements beside its witness for the instance that a displaced host
states; they write two records
back unchanged and bind no row.

Both writers read every row of the directory. An entry's host can be one
that the directory places in another zone: the end takes that host's
instance from its row, and the first standby record fills such an entry and
accounts for its listed instance from the same row.

Where the function refuses an end, the plan holds no `End` step for the
entry and names its host instead: on every tick outside warm-up the outcomes
read `Alarm(Binding)` on an `End` of that host, with no store write and no
detach, and the entry stays live and unbound. While a planned transfer of
the shard to another host is in flight, the plan keeps that `End` back and
names it in neither `Plan::refused` nor `Plan::mismatched`, and it keeps a
`Detach` that a statement holds out of `Plan::refused` in the same way, so
those ticks read no alarm on either. While the plan refuses the end
of a slot's host, the slot holds no in-flight unit and takes no `Attach`
step. It keeps its census place and asks for a unit again on the first
survey whose plan refuses the end no longer. A slot whose planned end waits
for a listing that the survey does not hold reads the same until a survey
reads the listing. While that end waits, the plan starts no other host for
the shard: the slot's host stays in the census, where the reservation of
another host returns `Taken`. A slot host that reads lost or yields its slot
is replaced as before. An end step that meets the same
state over a record that moved behind its survey returns the same alarm and
returns its write to the tick. On a survey with no listing of the volume the
end step of an unbound entry waits `Unlisted` and returns its write. The
wait follows the volume's own row of the listing: `complete.volumes` of
`status.json` reads false where the zone's listing failed, and it reads true
where that one row is absent, holds an unreadable attachment ID or shows the
volume in use with no attachment. The `End`'s `Wait(Unlisted)` outcome is the
signal in each case. Where the zone's listing failed, `volumes-unread` tickets
at the sixth such status in a row; no alarm row reads one volume's row. An
entry that binds its instance ends with no listing.

Under a row that names the host's attached instance, the record step's
`RowUnlisted` wait and the end's `Binding` alarm end once the other listed
instance detaches. No step of the loop detaches an instance that no entry
binds, so a listed instance that nothing accounts for holds every end of an
unbound entry of the volume until it detaches or the directory's row for its
host is corrected.
A row that names another instance takes a corrected directory: a later
version keeps each host's instance, so a corrected row is admitted only as
the first directory of a restarted process that runs the gated actuation.
Verify whose attachment a listed instance is before a row changes to name
it.

Replace the file whole, with `install`: write a new file with mode 0600,
owned by the service's user, beside the old one, run `check` on it, hold
its line to the approved values, and give `install` the digest that `check`
printed. `install` writes those bytes into a file of its own, syncs it,
renames it over the old one and
syncs its directory, so no reader sees it half written and the rename
outlasts a crash on a file system that honors the syncs
([the edit's commands](../runbooks/failover/README.md#editing-the-directory-file)).
A zone's first file goes in place the same way, ahead of the first `init`.

Keep the file in a directory of its own, which is no parent directory of
the configuration file and in which only root and the service's user can
make or replace an entry:
`/etc/kestrike-reconciler/directory/directory.json` beside
`/etc/kestrike-reconciler/config.json`. An edit makes a candidate and a kept
copy beside the file, renames the candidate over it and removes the copy, and
each of those acts changes the directory that holds the file. A runbook takes
a value of the configuration file as the running service's only behind a
comparison with the service's start
([RB-control-plane step 2](../runbooks/failover/RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage)),
which reads the change of each directory above the one that holds that file,
and on a file system other than xfs and ext4 the change of that one as well.
With the directory file in a directory that the comparison reads, one edit
leaves it unmet until the service starts again, and a cap raise stops on it
([RB-census step 3](../runbooks/failover/RB-census.md#step-3-raise-the-cap)).
With both files in one directory on xfs or ext4 an edit leaves the comparison
as it was. In a directory of its own the file has one reason more on every
file system: the service's user, who makes the candidate and the kept copy,
needs no right to replace the configuration file.

A host has the layout that stops the comparison where the directory of the
file that `directory` names is one of the directories above the configuration
file, or on such another file system the one that holds it. Compare them
by device and inode, `sudo stat -L -c '%d %i' --` on each, since a link or a
bind mount spells one directory in two ways. Moving the file changes
`directory`, restarts the service and removes a file that holds keys. No
runbook holds that move as a step, and this guide gives no commands for it.

### The partitions a zone needs

A host's `partition` decides which hosts can vote a takeover. A standby
takes a shard over on DEAD votes of hosts in two partitions other than its
owner's (INDIRECT-QUORUM in `crates/kestrike/src/failover/detect/host.rs`).
The loop counts as that standby's possible probers the hosts outside the
owner's partition, other than the standby, that can answer (QUORUM-PREMISE
in `crates/kestrike/src/failover/zone_loop/plan.rs`). So the loss of an
owner's host beside one further host leaves a standby its quorum where,
among the partitions other than the owner's, three hold a possible prober,
or two hold two each.

A standby that probes a silent owner also asks, in each window, every host
outside the owner's partition what that host hears itself (`Watch::asks` and
`Watch::hear` in `crates/kestrike/src/failover/detect/host.rs`). A host
answers while its own detector reads the owner alive on a healthy heartbeat
at most a window and the jitter old, or, where its detector does not track
the owner, while a verified heartbeat reached it that recently. A host that
does not hear the owner sends nothing. One answer withholds the standby's
naming of that owner for as long as a DEAD vote counts behind the answer's
receipt, and leaves its probe cycle, its votes and its count of suspects as
they were; a copy of an old answer adds nothing once a window and the jitter
have passed since its ask. The DEAD votes still decide a naming. A
host from which no answer arrives counts as nothing: the naming goes ahead
on the votes, and the takeover's fence keeps the shard to one owner. That
holds for a standby that is cut from every host that hears an owner. A
standby asks the hosts that its own directory version places, so it asks a
host that a newer version adds once it holds that version. An asked host
answers by its own detector bounds, so the hosts of a zone run with one set
of bounds.

Four limits hold. Each was counted in runs of the agents over a simulated
network.

- **A lost owner is named up to one window later** than without the asks,
  since a quorum that forms in a cycle's first window is judged again at
  that window's close. Where the standby starts anew, pauses or comes to
  suspect itself in that window, it begins again or names nobody. In the
  runs a naming was lost for good only beside two further faults that last:
  none of 220,000 runs with one lost host and at most one more fault lost
  it.
- **An answer withholds a naming for at most six and a half windows** behind
  the turn at which the last host outside the owner's partition took the
  owner's last heartbeat. A host that was paused takes its queue as new, so
  its pause counts into that turn.
- **While a zone rolls, the rule holds for an owner once its standby and one
  host that hears it both run the new build.**
- **With one host that hears the owner, and datagrams delayed by up to half
  a window, a standby can still name an owner that serves:** 196 of 1,000
  runs at sixteen hosts, where every run named it without the asks. With two
  such hosts none did.

Place a zone's hosts that are not retired in four partitions or more, with
two hosts in each. That shape meets the rule for every owner and standby,
and it recovers the loss of a whole partition by itself: two lost peers
stay below a standby's self-suspicion threshold of three (`SELF_SUSPECT` in
`crates/kestrike/src/host/agent.rs`). A third host in a partition ends that,
whatever the count of partitions: three lost peers reach the threshold, each
survivor that watches them suspects itself, and the shards of that partition
wait for a person. That holds where three of the lost hosts own a shard: the
loop names another standby in place of a lost one, and a lost host that no
record names counts for nobody. One placement group gives seven
partitions, so a zone of more than fourteen hosts in one placement group
holds a partition of three hosts, and the loss of that partition leaves its
shards to a person. So a zone that has to recover the loss of a
partition by itself grows by a partition of two hosts and keeps two hosts in
each. Such a zone recovers one partition and no host beside it: while a
further host is down that a shard's record still names, the loss of a
partition makes three lost peers, and its shards wait for a person. Past
that loss the zone host hold
applies as in any zone: while more hosts read lost or unknown than the
largest partition holds, and more than `host_hold` of the active hosts, the
loop starts no new standby attach until those hosts read live again or a
person retires them. Three partitions of three hosts are the smallest
other shape that meets the rule. There the loss of a whole partition leaves
that partition's shards to a person: three lost peers reach the threshold,
and a standby that suspects itself publishes no nomination.

Below the rule the loss of one host can leave a named standby whose
possible probers span one partition. A standing standby keeps its role, so
its row reads `Protected` with no blocker, and the owner's loss then leaves
the shard to a person under `QuorumUnreachable`
([RB-blocker](../runbooks/failover/RB-blocker.md#a-lost-owner-whose-standby-cannot-gather-a-quorum)).
Three partitions of two hosts are such a shape, since a standby's own
partition holds one prober, and so are four partitions of which two hold
one host.

A zone of three partitions takes a deploy wave with one host in flight.
While two restarting hosts load, the loop has no recovery room on them and
names a standby whose possible probers stand in one partition, which stays
named and leaves its shard with no owner once the owner is lost: on three
partitions of two hosts that held for 64 of 996 shard rows with two hosts
in flight and for 0 of 1,194 with one, and for 0 of 17,440 on four
partitions of two.

These readings come from runs of a simulated fleet whose named standbys
stand outside their owners' partitions. The load of the directory file
refuses no count of partitions, and neither `check` nor the loop holds a
zone to this rule.

### The zone's local disks

`disks` lists the devices that one host alone reaches: a disk of an instance
itself, or a volume attached to one instance. No listing of the volume
service shows an instance disk, so a person lists them. The loop checks the
list with the file. The pick of a disk for a shard's next generation goes over
the list (`pick` in `crates/kestrike/src/failover/zone_loop/disks.rs`), and the
loop's `Replace` step of a shard whose disk is lost takes the disk it gives. An
entry stays in the list until the disk's volume record reads retired: the loop
finds a lost disk whose retirement an earlier loop left by that entry, and it
gives up a disk it has picked once two lists in a row omit that disk's entry
and still hold the entry of the shard's own lost disk. The list is optional, and an
entry holds four fields:

| Field | Meaning |
| --- | --- |
| `host` | The number of a host that `hosts` lists in the file's `zone`. |
| `volume` | The volume ID that the disk was given at its bind on that host, `vol-` and 1 to 17 lowercase hexadecimal digits. |
| `reach` | `instance` for a disk of the host's instance, `attached` for a volume attached to that instance alone. |
| `units` | The whole disk's size in units of 4,096 bytes, the unit that a shard's `layout` counts in. A disk holds a layout where this is the layout's `units` plus 2 or more. |

Each refusal has a name of its own: `TooManyDisks` for more than 4,096 disks,
`UnlistedDisk` for a host that `hosts` does not list, `ForeignDisk` for one
that it lists in another zone, `SharedDisk` for the reach `shared`,
`EmptyDisk` for a size of 0, and `DuplicateDisk` for a volume listed twice.
All but the first name the disk's host. `disks` in a file of format 2, an
empty list included, reads
`` `disks` in a file of format 2: raise `format` to 3 once every loop of the zone runs a build that reads format 3 ``.

An earlier build reads format 2 alone and refuses a file of format 3 whole,
whether or not it lists a disk. A running loop of that build prints
`directory file <path>: format 3, expected 2` at each tick, reads no shard
and takes no step. A start of it exits 2, and the unit is not started again
(`RestartPreventExitStatus` lists 2). So every loop of the zone runs a build
that reads format 3 ahead of the first edit that writes it:
`kestrike-reconciler --version` prints `family=directory reads=2-3` for such
a build and `reads=2-2` for an earlier one. A rollback to an earlier build
takes the other order: first the file goes back to format 2 without `disks`,
by [the edit rules](../runbooks/failover/README.md#editing-the-directory-file),
and the running loop admits it, and then the earlier build starts
([RB-rollback](../runbooks/failover/RB-rollback.md#what-the-code-does)).

A replacement takes an `attached` disk only where the tick's volume listing is
whole, came in time and shows the disk on its host's instance alone, in no
`error` (`unfit` in `crates/kestrike/src/failover/zone_loop/succession.rs`).
So attach the volume to its host's instance ahead of the edit that lists it. A
listed disk that the provider does not show attached yet is passed over for
the next one, and it takes no volume record. With no other disk that fits, the
shard's row reads `Replacing` at `Open` with the blocker `NoEligibleHost`, and
the step's verdict still names a largest disk that is large enough. The
replacement goes on by itself once a listing shows the attachment, with no
further edit. No listing shows a disk of reach `instance`, so none is asked
for it.

The checks read the file and no device. A disk's volume ID is a word that a
person gave at its bind, and the list holds no serial number, so a disk
listed under the wrong host passes every check of the file. What refuses it
later is the owner's own open, which reads the format ID of the roots on the
device: where a root carries another format ID than the shard record's label,
the open ends `other-device` and writes nothing to the device
([RB-blocker](../runbooks/failover/RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one)).
A blank device holds no root and so no format ID to compare. Ahead of the
edit that lists a disk, a person therefore reads the disk blank on its host
and binds it there under the volume ID that the entry names. Two more rules
for that person, on a disk's size and on how long it stays listed, stand with
[the edit rules](../runbooks/failover/README.md#editing-the-directory-file).

## Status key file

64 lowercase hexadecimal digits, optionally followed by a newline: the
reconciler key, from which the service derives the key that seals its
status records. The file is private to the service's user.

## State directory

The state directory belongs to the service's user with mode 0700. `init`
creates it when its parent exists and the user may write there; otherwise
create it first, for example
`install -d -o kestrike-reconciler -g kestrike-reconciler -m 0700 /var/lib/kestrike-reconciler`.
`init` and `run` each hold an exclusive `flock` on it while they run, so a
second `init` or `run` on the same directory exits 4; `verdict` opens no
state directory and takes no lock, and `check` and `install` each open it
for one read and take no lock on it. The
directory holds `watermark`, the store
client's durable watermark, which only `init` creates. `init` and `run` reach
the files through the directory they opened and locked, so renaming the
configured path while one of them runs leaves it working in the locked
directory. Ahead of the lock, the open holds the path of the opened
directory in the calling thread's descriptor table,
`/proc/thread-self/fd/<n>/.`, to the directory it opened, since the service
names some of its files through that table. Where the path reaches another
directory, as under a mount over `/proc/thread-self/fd`, the start exits 4
with
`state directory <path>: the mount of the file /proc/thread-self/fd/<n>/. or of its directory could not be read: the path reached another directory than the held one`,
and where the path's open or the comparison fails, with that failure's
error behind the same text. `<path>` is the configured directory and `<n>` a
descriptor number of the service's process. The refused open took no lock
and read no entry. Keep the unit stopped and follow step 3 of
[RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service).

Give `init` an empty directory. The root of an ext4 file system holds
`lost+found`, so on a volume mounted for the service use a subdirectory of
the mount point as the state directory. The configured path names the
directory itself: a symlink there is refused, with or without a trailing
`/`.

Keep the three input files outside the state directory: the configuration
file, the directory file and the status key file. The service writes
`watermark`, `status.json`, `status.sealed` and their staged names there,
so an input under one of those names would be replaced. `init` and `run`
refuse an input whose file stands in the state directory, with exit 2 and
a line that names the field, as
`configuration field "directory": its file stands in the state directory /var/lib/kestrike-reconciler or is reached through it, which the service writes`,
or `configuration file: it stands in the state directory ...` for the
configuration file itself. Behind the lock on the state directory they
opened, and ahead of their first write there, they walk each input's path
as the kernel resolves it, a component at a time and through each link's
target, and compare every directory in which the walk looks a name up with
the locked directory, by device and inode number. Beside it they hold the
walk by which the load opened the file, each of whose directories the load
keeps open until the comparison, so that its numbers still name it there,
and refuse where either
walk passes the state directory: a file in it, a file in a directory below
it, as `<state>/sub/directory.json`, whose walk looks the name `sub` up in
it, a link in it to a file outside, a path that goes through a link that
stands in it, and a link that named a file there at the load. With the same
line they refuse an input that is the same file, by device and inode
number, as the entry at a name the service writes there, `watermark`,
`watermark.tmp`, `watermark.displaced`, `status.json`, `status.sealed`,
`.status.json.staged` or `.status.sealed.staged`, as a bind mount of
`status.json` at the input's path or a hard link to it outside the directory
is. They look each of
those names up twice, as the entry there and as the file that its
resolution ends at, so a symbolic link at `status.json` that leads to the
directory file is refused as a hard link there is, with the same line and
exit, and the link stands as it stood. A link whose target is missing
leads to no file and passes. A lookup of such a name that fails for
another cause, as a loop of links does, is a fault of the state directory
and refuses no input: the start ends at exit 4 with the line
``state directory /var/lib/kestrike-reconciler: the entry `status.json` could not be compared with the input files: Too many levels of symbolic links (os error 40)``.
They compare
the load's walks first: where the load's walk of an input passed the state
directory, the line is the one above, also where a walk behind the lock
fails. In every other case a walk that fails behind the lock prints the
load's line for that input behind the configuration file's path, as
`/etc/kestrike-reconciler/config.json: directory file: /etc/kestrike-reconciler/directory/directory.json: No such file or directory (os error 2)`.
`init` and `run` also refuse an input whose path passes a symbolic
link that stands on procfs, as `/proc/self`, `/proc/<pid>/cwd` and
`/proc/<pid>/fd/<n>` are, since such a link can name an object and no path.
The line is the load's line for that input, as
`/etc/kestrike-reconciler/config.json: directory file: /etc/kestrike-reconciler/directory/directory.json: the path passes a symbolic link of procfs, which can name an object and no path`.
A file that is moved into the state directory behind the comparison is not
seen, and each tick rereads the directory file at its configured path with
no such comparison. `verdict` walks no path: it opens each file
through the kernel's own resolution of its path, follows a symbolic link of
procfs as the kernel does, opens no state directory and makes no such
comparison. `check` and `install` open their files the same way and compare
the place of the directory file alone ([Commands](#commands)): where the
state directory opens, they walk the path of the directory that holds the
configured file as `init` and `run` walk an input's path.

Keep the directory on a read-write xfs mount or a journaled ext4 mount
(`data=ordered` or `data=journal`, barriers on), whose syncs make a renamed
file and its directory entry durable; the service checks the mount type at
no point. A state directory that has run before and lost its `watermark` has
lost the floor the store client checks reads against. The client takes its
floor from the `watermark` file it finds at its start, so restore a copy that
holds every raise the service made, such as one taken after the service last
stopped. A copy older than the last raise lowers the floor to the copy's
marks, and the client then accepts a store that has gone back to any version
at or above them. When no copy is known to hold every raise, keep the service
stopped: starting it over an older copy accepts that regression. `init`
refuses a directory that holds other entries, since a run over an empty
watermark accepts a store that has gone back to any version.

While the unit runs, the unit alone writes its `watermark`, and a copy goes
back over the file of a stopped unit alone. A running service does not
notice that another writer wrote over its file at the file's own length, as
`cp`, `dd conv=notrunc` and `rsync --inplace` write a copy there: a raise in
place looks at the link count of its file, at the file that the name holds
and at the length, and holds none of the file's bytes against its marks.
Within one block's write span, unchanged slots are written back as read. The
run prints no
line on the write and its status shows nothing of it, so no alarm row fires
for it, and a later start that loads the file takes its floor from it with
no line. The running process still holds every mark in memory and checks
each store result against them. A raise in place writes the slots of its
own marks and leaves every other slot as the copy left it, and a raise that
replaces the file whole writes the file's every mark from memory. So leave
such a unit running, start and restart nothing, keep the file, run no
`init`, lay no copy over it, and take the case to the escalation that step
W1 of `docs/runbooks/failover/RB-store-degraded.md` names: the process alone
holds the marks that the file lacks, and they end with it.

A store table that is deleted and made again under its name, as a first day
can bring, holds none of the records that the watermark of a run over the
first table marks. A later run that reads a marked record absent
withdraws and exits 3 under `Regression`, the status that ends the
run reads `ClientWithdrawn`, which `store-regression-reconciler` pages on,
and `init` refuses the state directory, which holds a watermark. A run
that keeps going has read no such record. The `watermark` holds no table:
the line `store table ...: opened, TableId ...` that each run prints
([Configuration file](#configuration-file)) names the table that run read,
and a run over the table made again prints another `TableId` under the
same word and endpoint than a run over the first table printed. A new
state directory with an `init` of its own starts the service again, and it
is sound only for a zone in which no tenure was ever taken, since a run
over an empty watermark accepts a store at any version: for a zone that
has served, step W1 of `docs/runbooks/failover/RB-store-degraded.md` forbids
it. No read that ships shows that fact once the first table is gone. The
journal's status lines hold the `states` of the ticks that ran, where
`Initial` counts a shard with no record or with a record at `E = 0`, and
they show nothing of a tenure taken between the last tick and the table's
removal; `status.json` holds the last tick alone, and `kestrike-record`
reads the table that stands. This guide therefore gives no act for a table
made again: keep the unit stopped and take the zone to the escalation that
step W1 names.

The table is the zone. A loop that starts over a table that holds records
takes them for its own zone's, over an empty watermark too, once one live
attach entry of a shard's active volume binds an instance that its
directory lists in its own zone, in any state, or once none of those
entries binds an instance: the key of a shard record holds the shard's number and
no zone, and a record made in the table that the loop opened passes the
client's `Namespace` check
([Store restore](../runbooks/failover/RB-store-degraded.md#store-restore)).
A zone that shall begin empty needs a table of its own.

A loop whose table binds instances, and none that its directory lists in
its own zone, holds every step: a host that the file lists in another zone
counts for nothing here. While that lasts, its warm-up hold stays on,
`warm-up-unended` fires, `shard-unserved` pages for each shard whose owner's
report it reads and finds not serving, and the journal reads once
`tick <n>: no live attach entry in store table "<table>" names an instance of this zone in directory file <path>, so the loop holds every step`.
The `table` or `region` word then names another fleet's table, or the
directory file is another zone's, was written anew without the zone's
retired hosts, or places the zone's own hosts in another zone. A zone's own
directory passes, since each later version keeps every host with its
instance.

Settle first whose table it is, by the operator's own record of the zone's
table and Region. Where it is another fleet's, stop the unit and set the
word right: the watermark then holds that table's marks, as below. Add no
row to the directory there. One instance listed in the zone ends the hold
for every record of the table, and a loop that writes then moves that fleet's
standbys. Where the table is the zone's own, the hold ends in the same run
at a directory that lists one of those instances, and a retired host
counts. A host that no compared directory lists enters as `retired` under
`--retire <host> --lost <host>`. List each host that the entries bind, since
the end of the hold shows one right row and says nothing of the others.
While the warm-up stays on for the host reports, no line and no member of
the document shows that end: the next start does, by printing the line again
or not.

Nothing binds the watermark's marks to a table. The client holds a shard
record to the opened table's `TableId` and each marked record to its mark.
A `table` or `region` word that names another fleet's table, whose shard
records name that table, passes the `Namespace` check. Where those records
pass the watermark's checks of version, `(g, E)` and checkpoint, as every
record does for a state directory's first run, the run goes on with its
store client admitted and raises the marks to that table's records. A run
that withdraws at one record keeps the marks that the records it read
ahead of that one raised. With the words set right again, a start over
the zone's own table exits 3 under `Regression` at the first record that
reads below such a mark, and so does each start behind it. The `opened`
line of each run ([Configuration file](#configuration-file)) tells this
from a store that went back: a run whose line names another table than the
zone's raised the marks.
[RB-control-plane step 3](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service)
holds that read.

The mount is one of two premises under the bytes a crash leaves, and the
disk under the mount is the other. A raise rewrites the 128-byte slots of its
marks in place and syncs the file's data once, or replaces the file whole
where it brings two or more new marks or finds no free slot, and each
start's reload replaces the file whole, with a synced copy of a format 3 file
and with the conversion of a format 2 file,
so the disk must write a 512-byte sector
whole or not at all (the row SECTOR-ATOMIC of `docs/storage-assumptions.md`)
and must hold what a returned sync wrote.
The deployment establishes that premise: the operator who chooses the device
and the file system verifies it before the first run, from the statement of
the device or of its provider on power-loss atomicity and on honored
flushes, for each layer between the mount and the media.
`cat /sys/block/<disk>/queue/physical_block_size` and `write_cache` beside
it print what the device reported to the kernel, the unit of an atomic
write and whether it holds a volatile cache: both are an inventory of the
disk, and neither verifies the premise. Where no such statement stands,
the premise is unverified. The service reads
neither file. On a mount and disk that meet both premises, a host crash, a
power loss or a
`SIGKILL` leaves a `watermark` that the next start loads with every mark a
returned raise wrote, so there a crash alone calls for no restored copy.
That holds where no sync of the run reported a failed writeback. A raise
whose write or sync fails withdraws the store client under `Log`, and the
run exits 3. The failure is held by that process alone, so a later start's
successful reload is no proof of the file: keep the unit stopped and
follow step 3 of
[RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service),
which takes that exit.
That outcome rests on a replay of the service's system calls into the trees
a cut can leave and on kills of the process, with no power cut, and it
assumes that the file size limit of the running process is not lowered
below the file's length during the run. A raise in place changes each
4,096-byte block of the file by one write call, so the outcome assumes as
well that the file system writes back in units of at most 4,096 bytes, that
one write call's change of a cached block lands whole, and that no writeback
reads a block while the raise changes it. With a larger unit, a crash can
leave a slot half changed, and the next start then refuses the file. Outside
the premises two outcomes
stand. A sector
written in part, or a renamed file whose bytes the mount lost, leaves a
file that fails the load's checks: the next start exits 4 with the line
`state directory <path>: ...`, which names the file `watermark` with the
condition `does not decode as a watermark`, and changes no byte of the file,
and step 3 of `docs/runbooks/failover/RB-control-plane.md` routes that exit.
A synced write or a rename that the disk lost whole leaves earlier bytes
that decode: the next start runs on that lower floor with no exit and no
line. Where such a loss is suspected, and behind a host crash or a power
loss on a disk whose premise is unverified, keep the service stopped
across a boot, by the disable and the stop of
[step R1 of RB-store-degraded](../runbooks/failover/RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore),
and take step W1 of that runbook, which holds a
restored copy to its proof and to two persons.
A run that ends inside a publish can leave `.status.json.staged` and
`.status.sealed.staged` in the directory, and a run that ends inside a whole
replace of the watermark can leave `watermark.tmp`. The next publish removes
the first, the next publish of a tick whose seal succeeded removes the
second, and the next open of the directory, by `init` or by `run`, removes
the third or refuses the directory with exit 4, as [Commands](#commands)
states for every open. A start reads neither of the first two.
A run that ends inside the reload of the `watermark` can leave
`watermark.displaced`. The next start removes that entry where it is a file
of the service's user with mode 0600 and one name and the `watermark`
meets its every mark, and refuses with exit 4 over any other entry there. The
paragraph under [Commands](#commands) states when the operator may move it
aside.

The service writes `watermark` in place, and a write in place changes the
bytes under every hard link of the file. `run` therefore refuses a
`watermark` with more than one hard link: it exits 4 with
`state directory <path>: the watermark file has more than one hard link`,
where `<path>` is the configured path, as in `init`'s line, ahead of
the store table's open. A second name made between that check and the
service's reload of the file refuses at the reload, once the table is open,
with the same exit and line. A `watermark` that its load or its reload
refused reads the same way, as the file `watermark` behind the path with one
of the three conditions that [Exit codes](#exit-codes) lists. A `watermark` that
gains a second name during a run fails the next raise that writes in place:
the store client withdraws under `Log`, the run exits 3, and the next start
exits 4 with the line above. The refused file decodes and holds every raise
the service recorded, so keep it and restore nothing: remove the file's
other names, and start once `stat -c %h` on the file prints 1.
`find <mount point> -xdev -samefile <state>/watermark` lists the names on
the file's mount. Take a backup of `watermark` as a copy (`cp`), which is a
file of its own. `ln`, `cp -l` and `rsync --link-dest` give the same file a
second name.

A `watermark` whose header states a format version that the build does not
read is refused and left as it stands. `run` exits 4 with
``state directory <path>: the file `watermark`: format version <found>, this build reads versions 2 and 3; run the binary that wrote it; the file stands as it was written``
ahead of the store table's open, and the same line ends a start whose
reload meets such a file. The line names a version only where the first 64
bytes of the file pass their digest and hold the format's magic, the
header layout that formats 2 and 3 share; a file of at most 134,217,728
bytes, the longest a watermark file can be, that fails either check
reads as a damaged one does, as the file `watermark` with the condition
`does not decode as a watermark`, and a longer file that fails either check
reads with the condition
`is longer than a watermark file can be, or its read ended short of its length`. The line
rests on that header alone, so it shows no damage in the rest
of the file and rules none out. Keep the file, restore no copy over it and
run the build that wrote it, which reads the file or names its damage. A
marked `watermark.tmp` beside such a file is kept; where it is kept for the
log beside it, its line names the same version and its step says to keep
both files in place and to run the build that wrote the `watermark`, which
reads it or names its damage: a stage that build keeps
as well goes by that build's own line. A `watermark.tmp` that the open keeps for its own
bytes beside such a file gets the same step from the open's one load of the
`watermark`, and its line names the version behind the entry's bytes.

The `watermark` stands on the state directory's own mount. Each open of
the file, by the sweep of a `watermark.tmp` that holds marks, by `run`'s
load and by the store client's reload, compares the mount ID of the opened
file with the mount ID of the directory that holds it, both read by `statx`
on open descriptors. A `watermark` that a mount covers, as a bind mount of
another file at that name does, is refused ahead of every read, write and
sync of the mounted file. Where the cover stands at `run`'s load, `run`
exits 4 with
`state directory <path>: the file watermark stands on another mount (mount ID <m>) than its directory (mount ID <n>)`,
where `<m>` is the file's mount ID and `<n>` its directory's,
ahead of the store table's open. Where a `watermark.tmp` that holds marks
in a layout the sweep proves stands beside the covered file, the open of the
directory exits 4 with the line that names that kept entry; the line's cause
holds the same text, and the line gives no step. A `watermark.tmp` that the
sweep keeps for its layout alone is kept with no look at `watermark`; the
open then loads `watermark` once to pick the line's step, and where the
cover stands at that load the line names the entry's bytes, ends with the
same placement text and gives no step, so the unit stays stopped with both
files in place. The sweep holds each staging entry it pins to the mount of
the directory as well, ahead of every read of the entry's bytes: a
`watermark.tmp` that a mount covers is kept, the open exits 4 with the line
that names it, whose cause reads
`its open failed: the file watermark.tmp stands on another mount (mount ID <m>) than its directory (mount ID <n>)`,
and the line gives no step.
A cover placed behind the load fails the store client's reload or the next
raise, whichever comes first. At the reload, once the table is open, the run
exits 4 with the same line. At a raise the name holds another file than the
one the service writes: the store client withdraws under `Log`, the run
exits 3, and the next start exits 4 with the line above. A bind of the
`watermark` at its own name keeps the file's device and inode, so it passes
a raise that writes in place. A raise that writes the whole file is refused,
since the rename of the new file over the bound name fails with `EBUSY`, and
the next open of the file is refused with exit 4 and the line above. Keep
the unit stopped and follow
step 3 of
[RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service).
The line alone does not show which file holds every raise: the entry
beneath the mount holds them only where no run wrote the mounted file, and
a build before this check read, wrote back and raised a mounted file in
place. A state directory that is itself a
mount point passes, since its files stand on its mount. The comparison needs
a kernel that reports a mount ID, Linux 5.8 or later: on an earlier kernel
`run` exits 4 with
`state directory <path>: the kernel reports no mount ID for the file watermark or for its directory`.
Where a read of a mount ID or the comparison of the opened file with the
entry it pinned fails, `run` exits 4 with
`state directory <path>: the mount of the file watermark or of its directory could not be read`
and that failure behind it. Each of the three lines holds the configured
path, as every exit-4 line of `run` does. The open of the directory gives the same text
for the file `watermark.tmp` where it reads a staged file. The same step of
RB-control-plane holds both lines.

## Status output

Each tick replaces two files in the state directory, each by a rename,
and then prints one line of `key=value` fields: `tick`, `zone`,
`shards`, `states`, `blockers` and `limits` (each name with its shard count, or
`-`), `census` (`-` when unread), `cap`, `inflight` (`unread` when the
census was unread), `owed` (the count of abandons the loop owes, a number
on every tick), `holds` (the holds that apply),
`complete` (the sources that answered in full) and `client` (`Admitted`,
or `ClientWithdrawn(<alarm>)`). A line reports that its tick's publish
completed; it is no handle on the files. The two paths always hold the
latest tick's files, so a later tick can replace either file before a
reader opens it. A reader that pairs the two requires the document's
`tick` to equal the sealed zone part's `tick` and its `observed_at_us` to
equal the seal's `sealed_at_us`. A tick stamps its seal with the wall-clock
reading in its document's `observed_at_us`, or with a higher stamp its run
holds: the run's previous stamp, or one microsecond above the stamp of the
`status.sealed` that the run read in the state directory at its start. Two
runs' stamps differ where the later run read the earlier run's last
status, and where it read none they differ
unless the wall clock stepped back to the same microsecond between them.
Tick numbers repeat across runs: each run counts from 1. A publish replaces
`status.sealed` and then `status.json`, so a new run's first seal stands
beside the previous run's last document between those two renames, and
after a crash or a failure between them until a later publish replaces
`status.json`; both read `tick` 1 when that document is the previous
run's first. When the wall
clock steps back during a run, the seal carries the run's previous stamp,
and each pair reads unmatched until the clock reaches that stamp. A run
that starts under a wall clock at or below the stamp it read carries one
microsecond above that stamp in each seal, and each of its pairs reads
unmatched until the clock passes it. A tick
whose publish fails prints no line. The files stay after the run ends, so
`Admitted` in an old document describes the client at that tick: judge
liveness by whether new statuses keep arriving.

Each tick stages and syncs both files while the previous ones stay in
place, then replaces `status.sealed` (or removes it for a tick whose seal
failed), syncs the directory, replaces `status.json` and syncs the
directory again, all before the line prints. A sealed status in the
directory is therefore the same tick as `status.json` or a newer one, on a
running host and after a host crash. A failure while staging leaves the
previous tick's files in place.

The state directory is private to the service's user, so under the unit
only that user and root can open the files. A verifier that checks
`status.sealed` needs a copy of the file and the derived status key, and
neither the state directory nor the reconciler key.

The files:

- `status.json`, `"format": 14`: the tick's `ZoneStatus`. Per zone:
  `status_schema` (the schema of the reconciler status that the build
  seals, whose zone part the document prints under `part`), `zone`
  (the zone's number), `tick`,
  `started_us` (the run's first tick), `observed_us` (the tick's start)
  and `ended_us` (the tick's end, read after its survey and seal) on the
  loop's clock, `overran` (true when `ended_us - observed_us` is above
  `tick_us`), `observed_at_us` (the tick's start) on the wall clock,
  `directory_version` (the directory the tick admitted, `null` when it
  admitted none), `directory_held` (the directory that the run's loop
  holds behind the tick's read, `null` while the run has admitted none and
  carries no refusal of the run before it),
  `census` (the census length, `null` when unread), `cap`,
  `cap_below`, `inflight` (the in-flight count, `null` when the census was
  unread), `unit_holders` (the shard and host of each unit the tick's
  admission counted, `null` when the census was unread, as the paragraph
  on the two limits below states), `owed` (the count of abandons the zone loop owes when the tick's
  survey runs, as the paragraph on the count below states), `holds`,
  `verdicts` (`live`, `lost`, `conflict` and `unknown`
  host counts, `null` when the tick admitted no directory and so formed no
  host verdicts), `complete`, `unnamed_volumes` (the count of listed
  volumes that read impaired or lost, hold a record short of retired and
  are named by no shard the tick read, `null` when the tick holds no
  count), `gate` (the deploy gate's reading at the loop's last deploy
  phase, whose members the paragraph on `gate` below lists,
  `null` while the loop's deploy phase is not open, which this service never
  opens), and `client` with `store_alarm`. Per shard:
  `shard`, `state` with its fields (`need`, `phase`, `host` for
  `Enrolling`; `phase` and `volume` for `Replacing`; `source`, `error` and
  `ticks` for `Unobserved`), `blocker`, `limit` (the limit of the
  configuration that the shard's start or attach step waits behind,
  `AttachStartsPerWindow` or `EnrollInflightMax`, and `null` for every
  other shard), `closed` (for a shard that reads `Closed`
  on its active volume's attach bound, the bound: `LiveCap`, `EntryCap`,
  `PairCap`, `OwnEntry` or `KeyTaken`; `EntryCap` for a shard that reads
  `Protected` while its record has no row for a mark the takeover fence
  owes; `null` otherwise), `target`
  (`generation`, `owner`, `attempts`), `exposure_us`, `overdue`,
  `unserved_us` (the time the loop has counted with nobody serving the
  shard, `null` where it holds no count: it has not judged the shard yet,
  its owner has sealed 30 reports in a row on which a survey read it
  served, with no survey between them that read it down, or a directory
  left it out since; the count needs a source of
  host reports, and this service installs none, so every document it
  writes prints `null`),
  `unserved_past` (whether nobody serves the shard and that time is past
  the bound of the alarm `shard-unserved`), `moved` and `class`
  (the serving class the tick's status builder counted for the shard:
  `Served`, `Recovering`, `Withdrawn`, `Blocked`, `Silent`, `Cold` or
  `Fresh`). The rows of one class number what the same tick's
  `status.sealed` holds for that class under `zones.classes`, whose labels
  are the same names in lower case; the service computes no class of its
  own. A document carries `class` from format 4 on, and `unserved_us` and
  `unserved_past` from format 7 on. `moved` is `null`, or,
  while the loop holds the shard as moved and unserved, an object of
  `count`, the owner changes the loop counts for the shard, and `last_us`,
  the loop time of the last one (MOVE-BOUND in
  `crates/kestrike/src/failover/zone_loop/slot.rs`); a document carries
  `moved` from format 10 on. An `Unobserved` shard's
  `error` is the store error for source `Store` (`Unavailable`, the error
  of a read that failed, reads `Unavailable(<fault>)` where every failed
  store read of the tick returned one fault, the word of that tick's
  `store:` line under [Failed reads](#failed-reads), and `Unavailable`
  alone where two of them returned different faults), the succession refusal
  for source `Succession` (`Zone`, `Version`, or `Departed`, `Unretired`,
  `Reassigned` or `Rezoned` with the host, as `Departed(Host(13))`), and
  `null` for source `Directory`. Its `ticks` is the count of consecutive
  ticks, this one included, on which the row has read `Unobserved`, under
  any source; a tick that reads the shard in another state ends the count,
  and each run of the service counts from 1. A document carries `ticks`
  from format 5 on. A tick that overran is published and
  sealed like any other; a reader that must discard one reads `overran`. The
  states and blockers are the names of `ShardState` and `Blocker` in
  `crates/kestrike/src/failover/zone_loop/status.rs`, whose module
  documentation gives their precedence, and the closed causes are the
  names of `Closed` in `crates/kestrike/src/failover/standbys.rs`. The
  classes are the names of `Class` in
  `crates/kestrike/src/failover/report/status/part.rs`, and the module
  documentation of `crates/kestrike/src/failover/report/status/build.rs`
  states the rule that gives a shard its class (ONE-CLASSIFICATION).
  The member `part` holds the zone part the same tick seals, under the
  field names and labels of
  `crates/kestrike/src/failover/report/status_contract.json`: a field the
  contract names `zones.<path>` stands at `part.<path>`, each count table
  holds one member per label, and a label reads in kebab case. The alarm
  catalog names a status signal by its contract path, so the signal
  `zones.blockers.census-full` of a row reads
  `jq '.part.blockers["census-full"]'` and `zones.stale_serving` reads
  `jq .part.stale_serving`. A gauge reads `used` and `limit`, or `null`
  while it is unavailable. `part.rows` names at most 32 shards outside
  the served class or served with no standby past their target, oldest
  first, each with its `class`, `standby` and `age_us`, and
  `part.omitted` counts the shards the rows leave out. `part` carries no
  tag: it is a copy for a person who reads `status.json`, and a verifier
  accepts `status.sealed` alone. The word `sealed` prints the same part
  from the `status.sealed` it authenticates ([Commands](#commands)). A
  document carries `part` from format 5
  on. Three states meet a reader of `part`:
  - Between a start of a build that writes format 5 or above and that
    run's first publish, the document in the state directory is the last
    one an earlier run wrote. A document that a build of a format below 5
    wrote holds no `part`. A reader
    that requires `part` refuses it by its `format` and reads the next
    tick's document.
  - A tick whose seal failed removes `status.sealed` and still writes
    `status.json`, whose `part` is the part that tick built.
  - A tick that admitted no directory, or that read no zone listing,
    writes the part that tick built: the flags of the sources it left
    unread read false, and the gauges it could not form read `null`.

  `Protected` has two meanings, by the reach that the shard's record
  states. On a `Shared` shard it says that the record names a standby
  whose host reads live, with a live attach of the active volume and its
  pair enrolled. A named standby whose possible probers come to span
  fewer than two partitions beside a live owner keeps its role and takes
  no successor, so its row reads `Protected` with no blocker until the
  owner reads lost or silent and the row names `QuorumUnreachable`
  (QUORUM-PREMISE in `crates/kestrike/src/failover/zone_loop/plan.rs`).
  On a shard of single reach (`Instance` or `Attached`),
  whose device one host alone reaches, it says that the shard takes no
  standby: no other host can take it over. The shard's entry in
  `part.rows` tells the two apart: beside the state `Protected`, `standby`
  reads `unneeded` on a shard of single reach alone. For a shard that
  `part.omitted` counts, read `reach` in the shard's record. Outside the
  loop's warm-up a shard of single reach reads `LossUnconfirmed` in the
  place of `Protected` while its owner's host does not answer. A shard of
  single reach whose record names an owner that the directory lists as
  retired carries the blocker `OwnerRetired`, in the warm-up and outside
  it, where its row would carry no blocker or `LossUnconfirmed` for that
  silent owner (`Zone::owner_retired` in
  `crates/kestrike/src/failover/zone_loop/plan.rs`). It is the blocker of
  a row that no earlier rule of the plan names: a row that reads a
  retirement request, a replacement, an impaired volume or a lost volume
  whose loss is unconfirmed keeps that state and its blocker over a
  retired owner as well. The loop gives such a record no need and plans
  no takeover of it, and it refuses a later directory that lists the host
  in another state, where a new run takes its first directory as it
  stands. So the row names a shard that no host the loop can call on
  serves or takes. `part.blockers["owner-retired"]` counts those
  rows, and no alarm row reads the count. A hold that the owner's entry
  states is named ahead of it on a `Protected` row, and an active volume
  whose record names another shard reads `ForeignVolume` in its place.

  While this service has no source of host reports, no host reads live.
  No `Shared` shard then reads `Protected`: one with a healthy, enrolled
  standby reads `StandbyUnknown` with the blocker `LossUnconfirmed`. No
  row reads the class `Served`, so the document names no shard as served.

  A row names its shard by number and carries no reach. The shard's record
  names the shard's volume in `active` and its hosts in `owner` and
  `standby`
  ([reading a store record](../runbooks/failover/README.md#reading-a-store-record));
  `target` gives the census slot's owner, and `null` where the shard has no
  slot. A host stands in a record and in a row as a number: the entry of
  that `host` under `hosts` in the directory file gives its `instance`
  ([Directory file](#directory-file)).

  The count `owed`: an abandon is the retirement of a created replacement
  volume that the loop decided, followed by the write that moves the
  shard's replacement receipt to its next attempt. The loop keeps one
  entry for each abandon it decided in its process memory, at most 64,
  from the write it spends on the abandon until the receipt's write
  commits or the entry ends in one of the other ways that ABANDON-OWED
  states (`OWED_MAX`, both in
  `crates/kestrike/src/failover/zone_loop/replace.rs`). `owed` is the
  number of those entries when the tick's survey runs
  (`ZoneStatus::owed`). The loop adds and ends an entry at an actuation
  alone, so the member is a number on every tick: a tick whose directory
  or store read failed prints the entries the loop held ahead of that
  survey, and that number is no read of the store. A new run of the
  service starts with no entry and counts from 0. In a build without the
  lab cfg this service runs the survey alone and actuates no step, so
  every document it writes prints `"owed": 0` and every status line
  `owed=0`; a count above 0 comes from a loop that runs the gated
  actuation, as the acting start of a lab build does. The count stands in `status.json`
  and the status line alone: `status.sealed` and its schema hold no such
  field, and no alarm row reads it. A document carries `owed` from format
  6 on, and a reader that requires it refuses a document of a lower
  format by its `format`.

  The member `gate` holds one deploy phase's reading of the gate (`GateReading`
  in `crates/kestrike/src/failover/rollout/gate/reading.rs`). Every member
  is of the tick that gave `state`: the loop keeps the reading it took
  behind that tick, so a rebuild or a command that reaches the gate
  between two ticks shows from the next deploy phase on. A phase that has
  run no deploy phase and no unread survey prints `Held` with `Rebuilding`
  beside the gate's members as they stand at the survey. Its members:
  - `state` and `reason`, under their variant names in
    `crates/kestrike/src/failover/rollout/gate.rs`.
  - `hold_alarm`: true once the installed wave took no step for the gate's
    hold-alarm bound, or `Held` stood on every tick that long. The sealed status holds the same reading as
    `zones.gate.hold_alarm`, label `raised` or `clear`, which the alarm
    row `wave-held` reads and `part.gate.hold_alarm` prints. Where the
    owners of a build roll by themselves again and again, some pair of each
    restarted host is dark on every tick: the wave reaches every owner,
    never reads `Done` and raises this alarm, so compare each owner's count
    of rolls with its count under the earlier build before you wait for
    such a wave. In one run of another session on the gate's double, a zone
    whose restarted owners rolled each 70 s and were dark 5 s read `Done`
    for its first color at tick 37 and for its second at no tick of 1,200.
  - `unreleased`: the count of the gate's unreleased actions.
  - `transfers`: the count of unreleased transfers among them. The
    others are restarts.
  - `moves`: the count of standing moves outside the gate.
  - `rebuilt`: whether the gate stands rebuilt. It reads false until a
    rebuild succeeds, and false again behind a refused rebuild and behind
    a reopen over a latched halt, until the next rebuild succeeds.
  - `halt`: the halt reason the gate holds latched, or `null`. A gate
    ahead of its rebuild publishes `Held` with `Rebuilding` and holds its
    halt here.
  - `abandoned`: at most 32 abandoned operations whose request can still
    run, the last ones in the order the gate took their rows, where a
    rebuild appends each row it restores. Each holds its `id` (32
    hexadecimal digits, the form of `entries.exit.operation` in a host
    report), `host`, `shard`, `generation`, `attempts` and `exiting`:
    whether a fresh report of the host shows that operation's exit in
    progress on its entry of the shard, `null` where the tick holds no
    fresh report of the host, read on the host's entry of the shard at
    the operation's tenure. A tick leaves an operation out where its own
    view holds the shard's record at a later tenure than the operation's,
    and a tick with no such record lists it again.
  - `abandoned_omitted`: the count of such operations the list leaves out.
  - `abandoned_rows`: the count of the abandoned actions whose row the
    gate holds: the operations that `abandoned` and `abandoned_omitted`
    cover and the ones whose request ended. A row leaves on the tick
    that reads the last of its readers in the gate, which HANDED of
    [RB-wave](../runbooks/failover/RB-wave.md) lists.
  - `rows_max`: the bound that `unreleased` and `abandoned_rows` count
    against together, 4,096. At it the gate refuses each new restart and
    handoff `receipts`, or `host-cap` where `unreleased` alone reads it.
  - `release`: `null` while the gate holds no installed release. Else the
    release's `id` as a decimal string, since an id is a 64-bit identity
    and a reader that takes JSON numbers as binary64 cannot tell two ids
    above 2^53 apart, its `target` digest (64 hexadecimal digits),
    `until_us` (the end of the authorization the gate holds, a number on
    the loop's clock, as `observed_us` is), `on_target` (the count of zone
    hosts whose fresh report names the target digest, a lower bound of
    the hosts that run it) and
    `canary_released` (true once the release's canary read its evidence or
    an `Abandon` ended it), `color` (the number of the color the
    authorization names) and `done` (the numbers of the release's colors
    recorded done, in the order the gate recorded them: at most the colors
    of the release's color order, which the loop holds to 4,096 a command).

  A tick that read no zone publishes `on_target` and each `exiting` as
  `null`: the tick read no report, so the two are unknown and not zero or
  false. A document carries these members from format 11 on, and
  `abandoned_rows` and `rows_max` from format 12 on. A document of
  a lower format holds `state` and `reason` alone, and a reader that
  requires another member refuses it by its `format` and reads the next
  tick's document.
  The member `run` holds four facts that the process read once, at its
  start, and every document of one run prints the same four.
  `run.invocation` is the value of `INVOCATION_ID` in the process's
  environment where that value is 32 lowercase hexadecimal digits, and
  `null` otherwise. systemd gives that variable to every process it runs
  as part of a unit, with the ID of the unit's invocation, the value
  `systemctl show -p InvocationID --value kestrike-reconciler` prints while
  that invocation stands. A match of the two shows that the environment of
  the process that wrote the document held the ID of that invocation. The
  unit's main process holds it. So does each process that inherits that
  environment: a child of the unit's process, and a program started by
  hand from a shell that holds the variable. A match shows that much and
  no more, and a process started outside the unit prints `null`, or the ID
  its caller's environment held. `run.directory` is the path of the
  directory file as the configuration named it at the start, the path each
  tick rereads; it reads `null` for a path that is no UTF-8 text, which a
  configuration file cannot spell. The path is text: it names the same
  file to a reader only where the reader resolves it as the process does,
  and the unit's process sees a temporary directory and home directories
  of its own ([Deployment](#deployment)). `run.debt_max_us` and
  `run.detach_settle_us` are the two bounds as the zone loop holds them,
  with every default applied, so an absent `debt_max_us` prints the value
  the loader derived from the `detach_settle_us` in force.

  The member `directory_read` states what became of the tick's own read of
  the directory file. Its `outcome` reads `admitted`, `refused` or
  `unread`. With `admitted` it holds `version`, the value
  `directory_version` prints. With `refused` it holds one of two members:
  `check`, the name of the check that refused the file, or `succession`,
  the succession rule that refused it against the directory last admitted,
  in the words of an `Unobserved` row's `error`, as `Version` or
  `Departed(Host(13))`, and beside it `sha256`, the SHA-256 of the bytes
  that the tick read at the path, or `null` where a check of the file
  itself refused it ahead of the read. With `unread` it holds `kind`, the kind of the
  error at which the open of the file, the read of its metadata or the
  read of its bytes failed, as `NotFound` or `PermissionDenied`. A `check`
  reads `Zone` for a file of another zone; `Relative`, `NotRegular`,
  `Owner`, `Writable`, `Shared` or `TooLarge(<bytes>)` for a check of the
  file ([Commands](#commands)); `Syntax`, `Format`, `Disks` or `Value` for a check
  of its shape; the listing refusal in the journal's form, as
  `MissingKey(Host(12))`; and the zone loop's own name for its refusal, as
  `Directory`, where the loop refuses a directory that passed the
  service's checks. The member holds a name, a host or shard number and,
  for `TooLarge` and for a layout refusal, the limit or the layout counts
  that the check compared, and no key and no other text of the file; the
  journal's line of the same `tick` holds the line, the column or the
  field. A `kind` is the standard library's name for the error in the
  toolchain that built the service, an open set whose words can change
  with a build, so a reader decides on `outcome` alone. The member reads
  `null` on a tick where the zone loop leaves the whole zone unobserved
  for a store error and states nothing of the file, which no path of the
  loop does on this tree ([Directory file](#directory-file)). The tick takes
  `observed_at_us` ahead of its read of the directory file: a file that
  stands at the path when the stamp is taken, or one that replaces it
  behind the stamp and ahead of the read, is the file that this tick
  reads. A document carries `run` and `directory_read` from format 8 on,
  and a reader that requires them refuses a document of a lower format by
  its `format`.

  The member `directory_held` states the directory that the run's loop
  compares its next read with: `version`, the version that the loop last
  admitted, and `sha256`, the SHA-256 of the bytes of the file that the
  admitting tick read. On a tick that reads `admitted` it is the tick's own
  file. On a tick that reads `refused` or `unread` it is what the last
  admitting tick held, and it reads `null` while the run has admitted no
  directory. A run that carries the refusal of the run before it
  ([Commands](#commands)) states what that run held, until it admits a
  directory. The digest is the one that `sha256sum` prints for a
  byte-for-byte copy of that file, as the copy that `install` keeps of the
  file it replaces, and `check` and `install` hold the copy that `--prior`
  names to it ([Commands](#commands)). A document carries `directory_held`
  and a refusal's `sha256` from format 14 on, and those two commands refuse
  a document of a lower format by its `format`. The document is a report: the zone loop, the gates and a
  takeover read the store and the loop's sources, and `status.sealed`, the
  status line and the alarm rows hold none of the three members.


  The members `limit` and `unit_holders`: the plan admits a new start
  under two limits of the configuration, and a row names the one its
  shard waits behind (`ShardStatus::limit`). A row reads
  `EnrollInflightMax` in two cases. In the first the admission had counted
  `enroll_inflight_max` units when it reached the shard's start, so the
  plan reserves no host for the shard on this tick and the row reads
  `Enrolling` in phase `Unreserved`. In the second the shard's census
  slot asked for a unit and found none free, so its attach record or its
  attach request waits and the row reads phase `Reserved` or `Recorded`.
  A row reads `AttachStartsPerWindow` where a unit was free, the shard's
  start opens a new attach, and the loop already holds
  `attach_starts_per_window` starts inside `attach_window_us`. A shard
  whose named standby reads silent takes half of those starts with the
  other such shards, and its row names the window only once the window
  holds every start. The admission judges the units ahead of the window
  (`Zone::admit` in `crates/kestrike/src/failover/zone_loop/plan.rs`), so
  a row that names the units can name the window on a later tick, once a
  unit is free. A start that the operator hold or the zone host hold
  stops names no limit, and neither does a census slot that waits for a
  unit while a hold stops its attach step; `holds` reports the hold. A row that names a
  limit keeps the state and the blocker it has: a limit is no blocker,
  and the sealed status counts none for it. `unit_holders` lists the
  units the admission counted, each as the `shard` and the `host` of its
  census slot: first the slots that `inflight` counts, by shard, then
  each fresh need the plan charged for a place and each reservation it
  admitted, in the order of their admission. Both members stand in
  `status.json` alone, and the status line counts the rows of each limit
  under `limits`: `status.sealed` and its schema hold neither, and no
  alarm row reads them. A document carries `limit` and `unit_holders`
  from format 9 on, and a reader that requires them refuses a document of
  a lower format by its `format`. A plan under the warm-up hold admits no
  start and gives no slot a step, so its rows name no limit and its
  `unit_holders` are the slots that `inflight` counts. A slot claims its
  unit only while its shard's row reads a state other than `OwnerUnknown`
  and `StandbyUnknown` (`owed` in `plan`,
  `crates/kestrike/src/failover/zone_loop/plan.rs`). This service reads
  no host report, so the row of each sound shard reads `OwnerUnknown` and
  its slot counts no unit. The row of a shard whose active volume turns
  impaired or lost leaves that state, so on that tick its census slot
  takes a unit, `inflight` rises by one and `unit_holders` lists the
  slot, with no step behind it. This service's
  loop stays under that hold in a run whose every admitted directory
  listed a host in the zone, as the paragraph on the report source below
  states.

  Two states keep a limit's starts or units with one shard, and the
  rows show each. In the first a shard's record names a lost standby and
  each successor enrolls and publishes no wait entry. The slot's clock
  fails each successor at its bound, the plan reserves the next host,
  and each reservation that opens a new attach takes one start of the
  window, so that shard takes start after start: its row reads
  `Enrolling` under one host after another, and a row the full window
  leaves out reads `AttachStartsPerWindow`. In the second a tick ends the
  attach of a slot host whose slot holds a unit. The same shard's next
  start passes the in-flight limit and adds no unit
  (`exchanges` in `plan`, `crates/kestrike/src/failover/zone_loop/plan.rs`),
  so `unit_holders` lists that shard under its next host and the rows
  that wait keep `EnrollInflightMax`. In both states the admission
  takes the starts in the plan's order, a fresh need first. A third
  state gives a unit back: while a planned transfer of a shard to another
  host is in flight, a census slot of that shard whose host holds no live
  attach waits for its attach record and holds no unit, so `inflight` and
  `unit_holders` leave it out and another shard's start can take the
  unit. Behind the transfer the slot asks again, and its row reads
  `EnrollInflightMax` while no unit is free.
- `status.sealed`: the tick's reconciler status, sealed under the key the
  status key file derives and named for the configured `writer`, in the
  layout `crates/kestrike/src/failover/report/status_contract.json`
  pins. A verifier accepts it with `StatusReader::accept`. A tick whose
  seal fails names the error on standard error and leaves no
  `status.sealed`. A verifier keeps the last four boots of a writer
  (`BOOTS`), each with the highest stamp it accepted from that boot, and
  each run of the service is a new boot. A verifier that keeps four boots
  refuses a boot it does not keep as `Duplicate` while that boot's stamp
  stands at or below the lowest stamp it kept. A run therefore seals no
  lower than the last stamp its own state directory holds. At its start it
  reads `status.sealed` there, the last status a run published, and each of
  its seals carries the higher of the wall clock's reading, one microsecond
  above that status's stamp and the run's previous stamp. A verifier that
  kept the directory's earlier runs then accepts the run at any reading of
  the wall clock, where each of those runs sealed above the stamp of the
  run before it: behind a step back across a restart, and behind a clock
  that ran ahead through earlier runs and was set right. The stamp counts
  only from a file of the service's user with no group or other permission
  and at most 17,616 bytes, the longest status, that verifies under the
  run's status key as a status of its `writer` in the schema the build
  seals. The first tick whose seal the floor raised prints, behind its
  publish,
  `tick <n>: the wall clock reads <w> us, <g> us below the last seal stamp this state directory held at the start (<s> us), so each seal carries <f> us until the clock passes it`
  on standard error, once a run: `<g>` is the time until the pairs match
  again where the clock keeps its rate. A verifier that accepts the run
  accepts these statuses. Remove no `status.sealed` to end the floor: the
  next run then reads no stamp. A run that read no stamp seals by
  the wall clock alone and says so behind its first tick's publish:
  `the state directory holds no status.sealed, so this run's seals carry the wall clock's reading`
  behind `init` and behind a last tick whose seal failed,
  `the state directory's status.sealed could not be read (<error>), ...`
  for a file that fails those checks or a read that fails, and
  `the state directory's status.sealed does not verify as a status of this run's writer (<refusal>), ...`
  for a damaged file, another key, another `writer` or a status of another
  schema. The first run on a build of another sealed schema prints the
  last of the three with `Schema { found: <n> }`, the schema of the file
  the earlier build left, under a clock that never moved; a zone's first
  run behind `init` and a host's first run behind a takeover that brought
  no `status.sealed` print the first. The line states what the run read at
  its start and shows no refusal by itself: a verifier that reads the
  run's schema accepts such a run where the wall clock did not step.
  Behind such a line, and under a state directory made anew, the
  floor is absent: after the wall clock steps back across that restart, or
  is set right behind four runs under a clock that ran ahead, a verifier
  can refuse the new run's statuses as `Duplicate` until a
  new seal carries a stamp above the lowest seal stamp it kept, and
  `status-absent` fires meanwhile. Correct the clock against a trusted
  source and keep the verifier's replay state. Read the journal back to
  the time the clock was set right. The line of any run since then counts
  for each later run: a later run reads the low stamp that the refused run
  wrote and prints no line. A run of an earlier build prints none.
  Give each reconciler that runs at one time a `writer` of its own. A
  verifier looks up the status key and keeps its boots under the writer's
  number alone, and an evaluator that follows the alarm catalog counts a
  status row over one series, a writer and a zone, and reads a status that
  omits a zone part of its writer as the end of that part's run. Two
  reconcilers of two zones under one `writer` are two boots of that writer,
  and each status of one omits the other's zone. A row that counts one
  report then fires again on each status of its zone while its condition
  holds, `volume-lost` once a tick for one lost volume, and a row that
  counts more than one report fires only where that many statuses of its
  zone arrive with none of the other reconciler's between them. Two loops
  that keep one `tick_us` publish in turn, and the catalog's 15 rows that
  count more than one report then stay silent for both zones,
  `store-unread`, `shard-blocked`, `volumes-unread` and `warm-up-unended`
  among them. Where the two
  hold different status keys, a verifier that holds one key for the number
  refuses every status of the other reconciler with `Tag`, and no row fires
  for that zone, `status-absent` among them, since the evaluator has
  accepted no status of it. A second loop on the same zone under the same
  `writer` shares the zone's series. Both starts exit 0 and no line names
  the fault, so compare the two hosts ahead of the second start: the first
  line of each `run` and `init`'s line of the times open with
  `zone=<zone> name=<name> writer=<n>`, and the configuration files hold the
  same numbers. The number is no secret: each `status.sealed` carries it in
  clear as the 8 bytes behind its magic and schema, where a verifier reads
  it ahead of the tag to look the key up. `status.json` holds no member
  for it.

The report source answers `Unreachable` for every host, so each active or
draining host reads `Unknown` and a retired host reads `Lost` from its
retirement. No owner entry then gives a shard its class: a row reads
`Blocked` from the state `VolumeImpaired` or `LossUnconfirmed` alone (the
third state of that class, `RetirementRequested`, is read from an owner's
entry and so needs a report source), and a shard whose state fixes no class
reads `Silent`, or `Fresh` where its owner reads `Lost`. An owner that
holds or parks therefore does not make its shard's row read `Blocked`.
While the admitted directory lists a host in the zone,
`complete` never lists `reports`. The warm-up hold ends once the settle
time has passed, each source has read complete on some tick of the run
(the store: answered, as below) and one such tick read the table's records
as this zone's ([State directory](#state-directory)), so it stays on for a run whose every
admitted directory listed a host in the zone. An admitted directory with no host in the zone counts as a
complete report read, and a later directory that adds hosts does not
restore the hold.
Behind an ended hold this service still hears no host.
A shard of single reach then reads `LossUnconfirmed` with the class
`Blocked` for the rest of the run, over a sound host and a sound device
as well, wherever its volume's health and its replacement give it no
other state. `shard-blocked` fires at the third such status and stands for
the rest of the run, so a shard that blocks later, as one whose volume's
status turns `impaired`, raises no firing of its own. `host-silent`,
`shard-silent` and `no-standby-past-target` fire where the hold kept them
quiet, and a firing of one of those three that stands when the service
starts again stays standing under the next run's hold, since a status
under the hold ends nothing. A start over a directory that lists a host
in the zone puts the hold back for that run. So the zone's first
directory lists the zone's hosts, and where the service started ahead of
them, a stop and a start of the unit behind the first install that lists
one put the run under the hold.
A directory refused before the run admits one yields a
document with no shard rows; once a directory is admitted, a refused
reread marks its shards `Unobserved`.

For the store source the warm-up hold waits for a tick on which the store
answered every read the plan uses. A volume-record read of the
unnamed-volume count (`unnamed_volumes`) that the store leaves unanswered
clears the store flag and reads the count null, and the hold can still end
on that tick. An absent record of a shard's active, spare or
later-generation replacement volume counts as an answer and leaves that
shard `Unobserved` with source `Store`, an `Absent` error and the blocker
`StoreUnavailable`; `complete` omits `store` on that tick. Stored bytes
that do not decode count as an answer too. A shard record, or a shard's
own volume record or replacement receipt, whose stored bytes do not decode
leaves that shard `Unobserved` with source `Store`, a `Codec` error and
the blocker `StoreUnavailable`; `complete` omits `store` on that tick as
well. Either read meets the store's part of the warm-up rule, while the
settle time and the other sources still apply. A shard record is the
exception at or below the version the store
client's watermark holds for it, such as an older version a stale read
returns or a record of a later format than the build reads, behind a way
back of the executable. The mark outlasts a restart, since `run` reloads
the watermark: bytes there that do not decode are a
regression (WATERMARK in `crates/kestrike/src/storage/store/client.rs`).
That shard's error reads `Regression(Value(...))`, the client withdraws,
every later read returns `Withdrawn`, and the run exits 3 after the tick.
Volume records, receipts and the census read `Codec`: receipts and the
census hold no mark, and the mark the client keeps in memory for a volume
record judges the version of a decoded record alone. A volume record that
decodes below that mark reads `Regression(Value(...))`, with the same
withdrawal and exit. A
looked-up volume record, or the reread receipt of a shard the directory
omits, that does not decode leaves every shard read and `store` in
`complete`. The volume whose record does not decode counts nothing beside
a loss, and no lost active volume earns a new decision while the record
or receipt stays undecodable. An undecided loss reads `LossUnconfirmed`.
On a shard with no retirement request and no receipt of a later
generation, a loss confirmed on an earlier tick reads `ReplacementHeld`
(`ReplacementExhausted` when no later generation remains) while the tick
still counts another impaired volume, and `LossUnconfirmed` on a tick
that counts none. A retirement request reads `RetirementRequested` first,
and a receipt of a later generation reads `ReplacementHeld` while it is
held and `Replacing` while it is not, whatever the tick counts; an unheld one
over an active volume that reads available, with no named spare that awaits
its flip, leaves the shard the state its own records give it. A read the
store did not answer, a withdrawn store client and a census that does not
decode count as no answer: they hold warm-up until a tick on which the
store answers, and after such a tick they do not restore the hold.

The stock `status-absent` alarm of
`crates/kestrike/src/failover/report/alarms.json` reads a zone's status
absent after 60 s without a new accepted status, counted on the
evaluator's receive clock. Keep `tick_us`, plus the tick's own duration and
the collection delay, below that window, or deploy the evaluator with that
row's window raised to match. Keep the unit's `RestartSec` above that window:
the unit restarts a run that ended 75 s later, so the next run's first
status arrives more than 60 s after the last status of the run before it,
and the row fires once for each run that published a status, ended and
was restarted by the unit, a single restart among them, where the
evaluator received the two statuses more than 60 s apart. A last status
whose collection delay exceeds the next run's first by more than the 15 s
between the delay and the window can keep the row quiet. A run that ends
before its first publish adds
its time to the gap of the run before it. A case of
`crates/kestrike-reconciler/src/cli_tests.rs` holds the unit's delay above
the row's window. The two times count on two clocks. The delay counts on
the service manager's `CLOCK_MONOTONIC`, which leaves out the time the host
is suspended, from the unit's entry into its dead or failed state behind
the run's exit: systemd 252 arms the restart timer at that clock's reading
plus `RestartSec` (`src/core/service.c` at the tag `v252`). The window
counts on the evaluator's receive clock from the last accepted status.
Between two accepted statuses of two runs lie the time from the last
publish to the exit, the 75 s, the start, the first tick and the collection
delay.

### The sealed status's schema

`status.sealed` starts with the four bytes `RSTS` and, in the two bytes
behind them, its schema as a big-endian number:
`od -An -tu1 -j4 -N2 <state>/status.sealed` prints `0 13` for schema 13. A
build seals one schema, the `schema` of the
`crates/kestrike/src/failover/report/status_contract.json` it ships, and a
reader built for one schema accepts that schema alone: it refuses a status
of another by name, `Schema { found: <n> }`, ahead of the key lookup and
the tag. The status line carries the same fields under every schema.
`status.json` prints under `part` the members of the schema that the
writing build seals: a build of schema 7 or of a later one prints
`part.owners_lost_unfenced` and `part.owners_lost_unfenced_replaced`, a
build of schema 9 or of a later one prints `part.moved_unserved` as well, a build of
schema 12 or of a later one prints `part.surveys_late` and `part.blockers["owner-retired"]` beside them, and a build of
schema 6 prints none of these. A document that lacks one of them was
written by a build of an earlier schema, between an upgrade and the new
run's first publish or behind a rollback, so a reader takes an absent
member as unread and never as zero. Builds of schemas 6 and 7 wrote
`format` 7, later builds of schema 7 write `format` 8 and `format` 9, a
build of schema 8 writes `format` 9, a build of schema 9 writes
`format` 10, the first builds of schema 10 write `format` 11, later
ones `format` 12, the first builds of schema 11 write `format` 12 and later ones `format` 13, and the first builds of schema 12 write `format` 13 and later ones `format` 14, and a build of schema 13 writes `format` 14: the `format` of `status.json`
numbers the document's other members and does not step with the schema.
From format 13 on the document names that schema as `status_schema`, the
number its run prints on the `status_schema=<n>` line, on every tick, a
tick whose seal failed included. A document of a lower format names none:
read the schema from the `status_schema=<n>` line of the run that the
document's `run.invocation` names, and where the document names no
invocation or that line is not read, record the document's `part.receipts`
as counts of an unread schema. The schema
decides what a count of `part.receipts` holds. Under schema 11 and each later one each receipt
counts once, a held one under `held` alone and every other one under its
phase. Under schema 10 and each earlier one a held receipt counts under its
phase and under `held` as well. A document of format 12 is of either schema,
so its `part.receipts.open`, `issued` and `created` hold the held receipts
or leave them out, and the document does not say which.

Each run prints the schema it seals once, as the line `status_schema=<n>`
on standard output, ahead of the status line of the first tick whose
sealed status it published. A run that ends before it publishes a sealed
status prints no such line. Under the unit the line stands in the journal, so a
reader of the journal learns the schema without the state directory, which
is private to the service's user.
[Step 1 of RB-control-plane](../runbooks/failover/RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service)
owns that read and states it whole: one reply of `systemctl show` that
reads `active` ahead of the match and an equal one behind it, the match of
the whole line in the journal of the running invocation, and exactly one
matching line. That line is
the one read of the schema the running service seals. Every other outcome
of that step's read is recorded as the running schema unread: a unit that
is not active, no matching line, and more than one.
The `od` command above reads the schema of the file it is given, and
`status.sealed` is a leftover file: it stays in the state directory from
the run that last published one, an ended run and a run of another build
among them, until a later tick replaces or removes it.

A start on a build that seals another schema than the evaluator's reader
accepts runs as every other start: the unit starts, prints its line at
every tick and writes a fresh and complete `status.json`. The evaluator
accepts no status of the zone from that start on, so in a zone whose status
it accepted before `status-late` and
`status-absent` fire after their windows, each at severity `ticket`, and
every other row that reads the status stays quiet, the pages among them,
as each row's `missing` member states. A zone whose status the evaluator
never accepted has no series that the two rows read absent, so neither fires
there, and their silence shows no reader. The service keeps running.
`status-late` fires at the first evaluation past its window behind the
last accepted status, 20 s as shipped against the 60 s of
`status-absent`, and stays quiet where that row does. An evaluator
that holds both readers, as the rule below asks, raises the same two
rows from the earlier reader's catalog behind every change of the schema,
a step up and a return alike, while the reader of the running schema
accepts each status: those tickets show the change, and by themselves
they tell no missing reader from a kept earlier one.

An executable names the schema it seals without a run: `--version`, run
from the file, prints the line `family=status.sealed writes=<n>-<n>`,
which names the schema at both ends ([Commands](#commands)). An executable
that answers `--version` with `unknown command` and exit 2 is of a build
earlier than that answer, and its schema is unread from the file. The
`schema` of a checkout's `status_contract.json` is no read of the schema
an executable seals.

So an install puts no file at the unit's path whose sealed status no
evaluator reads, and at a zone's first start that check ahead of the
install is the one guard. The status reader entry of
[RB-activation step 11](../runbooks/failover/RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)
is the one statement of that rule: what it reads of the staged file, when
the running invocation's line waives the reader check, what a stopped
unit takes, the order of the install, and the record that reads the
schema of a replaced file that has no `--version`. It gates an install
and holds no start. The reader comes with the alarm catalog of the same
build, which pins that build's status contract by path, schema and SHA-256
(`contracts.status` of `crates/kestrike/src/failover/report/alarms.json`):
a catalog's rows read the fields of the contract it pins. 
An equal schema waives no check for an executable whose service opens a deploy phase: a gate reason appended to `labels.gate.reason` at an unchanged schema (`operator-hold`, `own-build`, `owner-ended`) stands in no earlier contract of that schema, a reader built from such a contract refuses each status that carries the reason, and the reader is confirmed by the SHA-256 of the status contract that the executable's build pins. From schema 13 on a label joins a table of the status under a new schema alone, as [the intake rules](ci.md#intake) hold a change to.
A waived check
covers the reader alone: it reads no alarm catalog at an equal schema, and
two builds of one schema can carry two catalogs.

The evaluator keeps the earlier reader until no reconciler process that runs
seals its schema, a process started from a file that was since replaced or
removed among them, no reconciler executable that a
zone's deployment can start seals it, the installed executable of
a unit that is stopped, held after an exit or between two restarts and a
retained rollback executable among them, and the evaluator has read each
status sealed in it or that status is discarded on record, the
`status.sealed` that an ended or failed run left in its state directory
and a copy the collector holds among them, on a step up of the schema and
on a return to the earlier one alike. A running process seals the schema
of the file it was started from until it ends, so a replaced file alone
retires no reader. The running schema is read from the running
invocation's line and each startable file's with `--version`, as above.

The deploy gate compares no status schema. Its format table lists the
formats that one build of the fleet reads from another, and the status is
none of them: the reconciler seals each status whole at its tick and the
evaluator of its build reads it (FLEET-READ in
`crates/kestrike/src/failover/rollout/formats.rs`). So a wave and a
rollback between host builds are admitted across a step of the status
schema, and the step's migration is the evaluator's reader, as the
status reader entry and the paragraph on the status schema in
`docs/runbooks/failover/RB-rollback.md` state.

### From a printed field to the alarm row

`status.json` prints, as its member `part`, the zone part the alarm
evaluator reads. Each row of
`crates/kestrike/src/failover/report/alarms.json` whose `source` is
`status` reads one field of that part. The table lists those rows by the
printed field, one line a row. The cases of
`crates/kestrike/src/failover/report/alarm_tests/status_rows.rs` render
each line from the row's catalog entry and from its notes in
`crates/kestrike/src/failover/report/status_rows.json`, and hold the
table to that rendering. The document shows what the service published:
it shows neither that the evaluator accepted the status, since a tick
whose seal failed writes `status.json` and no sealed status, nor whether
a firing already stood. Read the unit's state and its journal first, as
step 1 of `docs/runbooks/failover/RB-control-plane.md` does, for every row:
behind an exit 2, 4 or 126 of the unit's last run with no status line of a
later run, read no `status.json`. The
columns read this way:

- **Fires when** and **In a row**: the row fires once the field meets the
  condition on that many accepted statuses in a row. The statuses are those
  of one writer host for the zone, and a new run goes on with them: a
  restart of the service, which gives the writer another boot, ends no run
  of statuses and no firing. The firing ends at
  the first accepted status on which the condition does not hold, and the
  row can fire again from there; `again after 30 clear` ends the firing
  only at the thirtieth such status in a row, and `again after 36 clear`
  at the thirty-sixth. `status.json` holds the
  latest tick alone, so one document shows the whole condition only for a
  row that needs one status.
- **Not while**: a status that prints this flag is skipped for the row,
  whatever else it prints. It counts nothing toward the row and ends
  nothing.
- **Still counts beside**: a status that prints this source flag `false`
  counts where it prints the **Only while** values and the field meets
  the condition, and is skipped otherwise. A zero or a `null` beside that
  flag is no end of the condition.
- **Only while**: the row reads only a status that prints these values.
  Any other status ends the row's run and its firing, unless a flag of
  the two columns before skips it.
- **rises by**: the counts under `part.events` and `part.store.outcomes`
  start from zero in each run of the service. A rise is the growth of the
  count between two statuses of one run that the evaluator accepted. The
  count of the run's first status, `tick` 1, is a rise where the evaluator
  accepted that status; the first status it accepts at a later `tick`
  gives the count that later rises start from, and no rise. A row with 1
  **in a row** fires at an accepted status whose rise reaches the number,
  and again only after an accepted status with a smaller rise; a row of
  `.part.events.begun` fires at each such status. A row that
  sums the rises of a time fires once they reach the number, and again
  only after their sum has fallen below it. A new run starts the count
  again and leaves a standing firing and the summed rises as they are. A
  count above zero in one document is therefore no firing.
- **One document shows**: what a single `status.json` shows of the row's
  condition, and where the service printed the earlier ticks.
- **Document names**: the jq path that names the shard in the whole
  document, or what the document leaves unnamed. The fourth read of
  [reading the reconciler status](../runbooks/failover/README.md#reading-the-reconciler-status)
  prints `part` with the document's identity and no shard row.
- **First act**: the step the row's runbook starts with.

| Printed field | Fires when | In a row | Not while | Still counts beside | Only while | Row | One document shows | Document names | First act |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `.part.blockers["attach-closed"]` | > 0 | 1 | `.part.flags["warm-up"]` true | `.part.flags.store` false | - | `attach-closed` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | `.shards[] \| select(.blocker == "AttachClosed") \| {shard, closed}` | RB-attach-slots step 1: name the bound |
| `.part.blockers["census-full"]` | > 0 | 1 | `.part.flags["warm-up"]` true | `.part.flags.store` false | - | `census-refused-full` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | `.shards[] \| select(.blocker == "CensusFull") \| .shard` | RB-census step 1: read the census |
| `.part.blockers["quorum-unreachable"]` | > 0 | 1 | - | `.part.flags.store` false; `.part.flags.reports` false; `.part.flags.instances` false | - | `quorum-unreachable` (page) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands, and again at each later one whose count is above the last one read. One document shows no rise | `.shards[] \| select(.blocker == "QuorumUnreachable") \| .shard` | RB-blocker.md, a lost owner whose standby cannot gather a quorum, step Q1: read the premise |
| `.part.blockers["replacement-exhausted"]` | > 0 | 1 | - | `.part.flags.store` false | - | `replacement-exhausted` (page) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands, and again at each later one whose count is above the last one read. One document shows no rise | `.shards[] \| select(.blocker == "ReplacementExhausted") \| .shard`; where the count is above 0 and no row reads so, take the shard from an earlier or later document whose row does: the tick decided no loss of the shard's lost volume, or left the shard's record unread | decision table of RB-route-recovery: read the shard row's state, then RB-correlated-hold step X1 (an exhausted generation) |
| `.part.blockers["standby-silent"]` | > 0 | 1 | - | `.part.flags.store` false; `.part.flags.reports` false; `.part.flags.instances` false | - | `standby-silent` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands, and again at each later one whose count is above the last one read. One document shows no rise | `.shards[] \| select(.blocker == "StandbySilent") \| .shard` | decision table of RB-route-standby-capacity: read the shard rows whose blocker reads StandbySilent, each shard record's standby and active volume, then the last report of that standby's host; an observation |
| `.part.blockers["store-unavailable"]` | > 0 | 6; again after 30 clear | - | - | - | `store-unread` (ticket) | the condition on this tick. The row needs 6 accepted statuses in a row that meet it: read 5 more documents one tick apart, or read what the service printed on the earlier ticks from status line: `blockers=StoreUnavailable:<n>` | `.shards[] \| select(.blocker == "StoreUnavailable") \| {shard, source, error, ticks}` | decision table of RB-route-store: read the shard rows with source Store, then a record that does not decode, or RB-store-degraded for failed reads; a `Replacing` row prints no source and names a listed disk whose record did not read: step L1 of RB-correlated-hold |
| `.part.budgets.attempts` | used / limit >= 0.9 | 1 | - | `.part.flags.store` false | - | `budget-attempts` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | none: the gauge names no shard | decision table of RB-route-ownership: record the gauge with the tick and escalate |
| `.part.budgets.generation` | used / limit >= 0.9 | 1 | - | `.part.flags.store` false | - | `budget-generation` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | none: the gauge names no shard | decision table of RB-route-ownership: record the gauge with the tick and escalate |
| `.part.budgets.lsn` | used / limit >= 0.9 | 1 | - | `.part.flags.store` false | - | `budget-lsn` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | none: the gauge names no shard | decision table of RB-route-ownership: record the gauge with the tick and escalate |
| `.part.census` | used / limit >= 0.9 | 1 | - | `.part.flags.store` false | `.part.flags["cap-below"]` true | `census-near-cap` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | the zone; `.part.census` prints `used` and `limit` | RB-census step 1: read the census |
| `.part.classes.blocked` | > 0 | 3; again after 30 clear | - | `.part.flags.store` false; `.part.flags.volumes` false | - | `shard-blocked` (ticket) | the condition on this tick. The row needs 3 accepted statuses in a row that meet it: read 2 more documents one tick apart | `.shards[] \| select(.class == "Blocked") \| .shard`, or `.part.rows[] \| select(.class == "blocked")` | RB-blocker step 1: find the blocked shard |
| `.part.classes.recovering` | > 0 | 6 | - | `.part.flags.store` false | - | `shard-recovering` (ticket) | the condition on this tick. The row needs 6 accepted statuses in a row that meet it: read 5 more documents one tick apart | `.shards[] \| select(.class == "Recovering") \| .shard`, or `.part.rows[] \| select(.class == "recovering")` | RB-blocker.md, a shard that stays recovering |
| `.part.classes.silent` | > 0 | 6 | `.part.flags["warm-up"]` true | - | - | `shard-silent` (ticket) | the condition on this tick. The row needs 6 accepted statuses in a row that meet it: read 5 more documents one tick apart | `.shards[] \| select(.class == "Silent") \| .shard`, or `.part.rows[] \| select(.class == "silent")` | decision table of RB-route-telemetry: read .part.classes.silent, .part.rows and .part.omitted; an unread shard goes by its row's source |
| `.part.enrolling_past` | > 0 | 1 | `.part.flags["warm-up"]` true | `.part.flags.store` false | - | `enrolling-past-stuck-bound` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | near: `.shards[] \| select(.state == "Enrolling") \| {shard, need, phase, host, blocker, exposure_us}`; the document prints no enrollment time | decision table of RB-route-standby-capacity: read the Enrolling rows on this document and the ones before it, then go by the row's blocker, or by its phase where it prints none |
| `.part.events.attaches.failed` | rises by at least 1 | 1 | - | - | - | `attach-failed` (ticket) | the count since the run began. One document shows no rise: see **rises by** | none: the count names no shard, volume or host | RB-attach-slots step 1, whose deviation holds this row: the read that binds the refused request's target is marked TBD - BLOCKS EXECUTION |
| `.part.events.begun.fence` | rises by at least 1 | 1 | - | - | - | `fence-overdue` (page) | the count since the run began. One document shows no rise: see **rises by** | none: the document prints the count and no shard | RB-retirement step F1: find what stops the fence |
| `.part.events.begun.foreign` | rises by at least 1 | 1 | - | - | - | `fence-foreign` (page) | the count since the run began. One document shows no rise: see **rises by** | none: the document prints the count and no shard | RB-retirement step F1: find what stops the fence |
| `.part.events.begun.unserved` | rises by at least 1 | 1 | - | - | - | `shard-unserved` (page) | the count since the run began. One document shows no rise: see **rises by** | `.shards[] \| select(.unserved_past) \| .shard`; a shard that serves again prints `unserved_past` false and keeps its counted time in `unserved_us` | RB-shard-unserved step 1: name the shards |
| `.part.events.refused.flag` | rises by at least 1 | 1 | - | - | - | `report-label` (ticket) | the count since the run began. One document shows no rise: see **rises by** | none: the document prints the count and no host. The unit's journal names the host the loop asked, `report of host <h>: refused (Flag)`, until its closing line for that host | decision table of RB-route-deploy: read the count, the silent hosts and the gate, name the host from the journal's line, and follow the runbook's escalation for the return of a host whose build seals a label outside its schema's tables, which is marked TBD - BLOCKS EXECUTION |
| `.part.events.refused.schema` | rises by at least 1 | 1 | - | - | - | `report-schema` (ticket) | the count since the run began. One document shows no rise: see **rises by** | none: the document prints the count and no host. The unit's journal names the host the loop asked, `report of host <h>: refused (Schema { found: <s> })`, until its closing line for that host | decision table of RB-route-deploy: read the count and the gate, then record an observation during a wave that changes the report schema; outside such a wave, name the host from the journal's line first, and follow the runbook's escalation for the return of a host outside the format set, which is marked TBD - BLOCKS EXECUTION |
| `.part.events.refused.tag` | rises by at least 1 | 1 | - | - | - | `report-forged` (page) | the count since the run began. One document shows no rise: see **rises by** | none: the document prints the count and no host. The unit's journal names the host the loop asked, `report of host <h>: refused (Tag)`, until its closing line for that host | decision table of RB-route-telemetry: record the count with the tick, then RB-control-plane step F1 (compare the keys), which reads the host from the journal |
| `.part.flags.instances` | is one of [false] | 6 | - | - | - | `instances-unread` (ticket) | the condition on this tick. The row needs 6 accepted statuses in a row that meet it: read 5 more documents one tick apart, or read what the service printed on the earlier ticks from status line: `complete=<sources>` | the zone's instance listing | decision table of RB-route-control-plane: read complete.instances and verdicts, then RB-control-plane step 1 |
| `.part.flags.store` | is one of [false] | 6 | - | - | `.part.flags.reports` false; `.part.flags.instances` false; `.part.flags.volumes` false | `sources-unread` (ticket) | the condition on this tick. The row needs 6 accepted statuses in a row that meet it: read 5 more documents one tick apart, or read what the service printed on the earlier ticks from status line: `complete=<sources>` | the zone; `.directory_version` is null on a refused directory file, and `.shards[] \| select(.source == "Directory" or .source == "Succession") \| {shard, source, error}` shows the refusal where the run admitted a directory before; a row with source `Store` shows a failed store read | decision table of RB-route-control-plane: read complete and the rows with source Directory or Succession, then RB-control-plane step 1 |
| `.part.flags.volumes` | is one of [false] | 6 | - | - | - | `volumes-unread` (ticket) | the condition on this tick. The row needs 6 accepted statuses in a row that meet it: read 5 more documents one tick apart, or read what the service printed on the earlier ticks from status line: `complete=<sources>` | the zone's volume listing | decision table of RB-route-control-plane: read complete.volumes, then RB-control-plane step 1 |
| `.part.flags["cap-below"]` | is one of [true] | 1 | - | - | - | `census-cap-below-shards` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | the zone; `.cap_below` prints the cap and the shard count | RB-census step 1: read the census (step 4 holds a cap kept below by choice) |
| `.part.flags["warm-up"]` | is one of [true] | 30 | - | - | - | `warm-up-unended` (ticket) | the condition on every tick of the run so far, since the flag does not come back within one run: with `tick` at 30 or more the row has fired where the evaluator accepted 30 of those statuses in a row, and at a lower `tick` it can have fired too, since the evaluator counts on across runs that each end in warm-up. Earlier ticks: status line: `holds=warm_up` and `complete=<sources>` | the zone; the status lines' `complete` lists the sources that read complete on each tick | decision table of RB-route-control-plane: read holds.warm_up, then the complete field of each status line since the start |
| `.part.gate.hold_alarm` | is one of ["raised"] | 1 | - | - | - | `wave-held` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | the zone's deploy gate: `.gate.state`, `.gate.reason` and `.gate.hold_alarm` | decision table of RB-route-deploy: read gate, then RB-wave step 4 (a held wave) |
| `.part.gate.state` | is one of ["halted"] | 1 | - | - | - | `wave-halted` (page) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | the zone's deploy gate: `.gate.state` and `.gate.reason` | decision table of RB-route-deploy: read gate, then RB-wave step 5 (a halted wave) |
| `.part.hosts.self_suspect` | > 0 | 1 | - | - | - | `self-suspect-zone` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | none: the document prints the count and no host | decision table of RB-route-network: record the count with the tick, then each host's report |
| `.part.hosts.silent` | used / limit > 0 | 1 | `.part.flags["warm-up"]` true | - | - | `host-silent` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | none: the document prints `used` and `limit` and no host | decision table of RB-route-telemetry: record the gauge with the tick; an observation |
| `.part.moved_unserved` | > 0 | 1 | `.part.flags["warm-up"]` true | - | - | `moved-unserved` (page) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands, and again at each later one whose count is above the last one read. One document shows no rise | `.shards[] \| select(.moved != null) \| {shard, moved, blocker, class}` | decision table of RB-route-standby-capacity: read the shard rows whose moved is an object, each row's blocker and class, then the shard record and the report of the owner's host; the owner's entry goes to RB-blocker |
| `.part.needs.fresh` | > 0 | 3 | - | `.part.flags.store` false | - | `need-fresh` (ticket) | the condition on this tick. The row needs 3 accepted statuses in a row that meet it: read 2 more documents one tick apart | near: `.shards[] \| select(.state == "Enrolling" and .need == "Fresh")`; a row in another state prints no `need` | decision table of RB-route-standby-capacity: record .part.needs.fresh with the tick, then the shard rows' state and blocker |
| `.part.needs.fresh` | > 0 | 3 | `.part.flags["warm-up"]` true | `.part.flags.store` false | `.part.flags["zone-host"]` true | `fresh-held-zone-host` (ticket) | the condition on this tick. The row needs 3 accepted statuses in a row that meet it: read 2 more documents one tick apart | near: `.shards[] \| select(.state == "Enrolling" and .need == "Fresh")`; a row in another state prints no `need` | decision table of RB-route-standby-capacity: read holds.zone_host, verdicts and complete.instances |
| `.part.needs.fresh` | > 0 | 3 | `.part.flags["warm-up"]` true | `.part.flags.store` false | `.part.flags.operator` true | `fresh-held-operator` (ticket) | the condition on this tick. The row needs 3 accepted statuses in a row that meet it: read 2 more documents one tick apart | near: `.shards[] \| select(.state == "Enrolling" and .need == "Fresh")`; a row in another state prints no `need` | decision table of RB-route-standby-capacity: read holds.operator, then RB-zone-hold |
| `.part.owners_ended` | > 0 | 3 | - | `.part.flags.store` false | - | `owner-attach-ended` (ticket) | the condition on this tick. The row needs 3 accepted statuses in a row that meet it: read 2 more documents one tick apart | none: the document prints the count and no shard | decision table of RB-route-recovery: record the count with the tick; an observation, and during a handoff the operator is running RB-handoff (a transfer to an ended target) |
| `.part.owners_lost_unfenced` | > 0 | 6; again after 36 clear | - | `.part.flags.store` false; `.part.flags.instances` false; `.part.flags.volumes` false | - | `owner-lost-unfenced` (ticket) | the condition on this tick. The row needs 6 accepted statuses in a row that meet it: read 5 more documents one tick apart | none: the document prints the count and `.part.owners_lost_unfenced_replaced`, and no shard | decision table of RB-route-ownership: record both counts with the tick, then step U1 (record the reading and escalate); an observation |
| `.part.receipts.held` | > 0 | 1 | - | `.part.flags.store` false | - | `replacement-held` (page) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands, and again at each later one whose count is above the last one read. One document shows no rise | near: `.shards[] \| select(.state == "ReplacementHeld")`; a held receipt behind a retirement request reads `RetirementRequested`, and a row can read `ReplacementHeld` with no receipt | RB-correlated-hold step 1: list the zone's impaired and lost volumes |
| `.part.receipts.issued` | > 0 | 90 | - | `.part.flags.store` false | - | `replacement-issued` (ticket) | the condition on this tick. The row needs 90 accepted statuses in a row that meet it: read 89 more documents one tick apart | no shard: the count is the zone's; near: `.shards[] \| select(.state == "Replacing" and .phase == "Issued")` for a receipt that no hold keeps, and naming every counted shard takes each listed shard's receipt and shard record from the store | decision table of RB-route-recovery: record the count and `.part.receipts.held` with the document's tick and `.status_schema`, then read each listed shard's receipt and shard record, and each counted receipt again 90 ticks later |
| `.part.stale_serving` | > 0 | 1 | - | - | - | `stale-serving` (page) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands, and again at each later one whose count is above the last one read. One document shows no rise | none: the document prints the count and `.part.stale_oldest_us`, and no host or shard | decision table of RB-route-ownership: record both fields with the tick, then RB-blocker step V1 (compare the host with the record) |
| `.part.standby.past` | > 0 | 1 | `.part.flags["warm-up"]` true | `.part.flags.store` false | - | `no-standby-past-target` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands, and again at each later one whose count is above the last one read. One document shows no rise | `.part.rows[] \| select(.standby == "past") \| .shard` (at most 32 rows; `.part.omitted` counts the rest) | decision table of RB-route-standby-capacity: read the shard row's exposure_us, overdue, state and blocker, then step G1 |
| `.part.store.alarm` | is one of ["regression","checkpoint","log"] | 1 | - | - | - | `store-regression-reconciler` (page) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | the service's store client: `.client` and `.store_alarm`; an `Unobserved` row's `error` names a key only as `Regression(Value(...))` and a shard only as `Regression(Checkpoint(...))`, and `Log` and `Withdrawn` name none | decision table of RB-route-store: read the firing, the stopped run's last ClientWithdrawn line, then client and store_alarm |
| `.part.store.alarm` | is one of ["namespace"] | 1 | - | - | - | `store-instance-change-reconciler` (page) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | the service's store client: `.client` and `.store_alarm` | decision table of RB-route-store: read the stopped run's last ClientWithdrawn line, then client and store_alarm, then RB-store-degraded step R1 |
| `.part.store.outcomes.unknown` | rises by at least 3 | - | - | - | - | `store-unknown-rate-reconciler` (ticket) | the count since the run began. One document shows no rise, and the row sums the rises of 600 s: see **rises by** | the zone's store client | RB-store-degraded step 1: confirm the outage |
| `.part.surveys_late` | > 2 | 1 | - | - | - | `surveys-late` (ticket) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands | the zone; `.part.surveys_late` is the run's length at the document's tick, and the document prints no shard for it | RB-control-plane, a late status: read the unit's state and `.part.surveys_late`, then the overrun line of each counted tick for the source that took the time |
| `.part.tick` | no new status is accepted | - | - | - | - | `status-absent` (ticket) | its own age: `observed_at_us`, the service's wall clock at the tick's start, against the reader's clock. The row needs one accepted status of the zone, and fires once more than 60 s pass behind the last one on the evaluator's clock | the zone and the service: `.observed_at_us` is the document's wall-clock time | RB-control-plane step 1: tell an outage from a stopped service |
| `.part.tick` | no new status is accepted | - | - | - | - | `status-late` (ticket) | its own age: `observed_at_us`, the service's wall clock at the tick's start, against the reader's clock. The row needs one accepted status of the zone, and fires once more than 20 s pass behind the last one on the evaluator's clock | the zone and the service: `.observed_at_us` is the document's wall-clock time | RB-control-plane step 1: tell an outage from a stopped service; beside a unit that is active, its section on a late status |
| `.part.unnamed_volumes` | > 0 | 3 | - | `.part.flags.store` false; `.part.flags.volumes` false | - | `volume-unnamed` (ticket) | the condition on this tick. The row needs 3 accepted statuses in a row that meet it: read 2 more documents one tick apart | none: no shard names the volume, and the document prints no id of the stranded volume | RB-volume-unnamed step 1: find the stranded volume |
| `.part.volumes.lost` | > 0 | 1 | - | - | - | `volume-lost` (page) | the condition on this tick: the evaluator fires the row at one accepted status that meets it, where no firing stands, and again at each later one whose count is above the last one read. One document shows no rise | near: a shard row's `state` is a clue (`Replacing`, `ReplacementHeld`, `LossUnconfirmed`, `ReplacementExhausted`, `RetirementRequested` in front of a lost volume, `VolumeImpaired` where the count is carried, or `Protected` or `Initial` for a retained loss), and a counted shard can read a state with no sign of loss; the shard record's `active:` line names the volume, and the document prints no id of the lost volume | decision table of RB-route-device: read the shard rows' state, then step G1 (the zone's volumes joined with their status checks) |
| `.part.volumes.unknown` | > 0 | 36 | - | `.part.flags.store` false | - | `volume-unjudged` (ticket) | the condition on this tick. The row needs 36 accepted statuses in a row that meet it: read 35 more documents one tick apart | no shard and no volume: the count is the zone's. The zone's joined volume listing names each volume with no status value, and an `active:` or `spare:` line of a shard record, or the `phase:` line of a later receipt, that names no listed volume names one the listing leaves out | decision table of RB-route-device: read complete.volumes, then step G1's joined listing and its rows 6 and 8 for each volume that a record names with no status value or no row |

## Failed reads

A tick names on standard error each source whose reads failed in it, one
line a source, behind the tick's publish and ahead of its status line:

```text
kestrike-reconciler: tick 4: instances: DescribeInstanceStatus answered HTTP 403 with the code UnauthorizedOperation
kestrike-reconciler: tick 4: volumes: DescribeVolumes failed at Exchange after 10.000312s: timed out
kestrike-reconciler: tick 4: store: GetItem of shard#7 returned Transport; 5 reads of this source failed in the tick
```

The source is `store`, `instances` or `volumes`, the words of the status
line's `complete=`. The line names the source's first failed read of the
tick, and a count follows where more than one read of the source failed
in it. Where a failed read of the source returned another fault than the
first one, the words `; the first with another fault: ` and the first
such read follow the count, as
`GetItem of shard#2 returned ThrottlingException`. The line names that one
read: a read whose fault is a third one stands in no line, and a shard
row's `error` names a fault only where every failed store read of the
tick returned one fault ([Status output](#status-output)).
A tick with no failed read of the source prints no such line. A store read
that failed at its first send and answered at its second
([Store reads](#store-reads)) counts as one failed read, so a tick that
read every shard can print a `store:` line.

- `store`: the key of the record the read asked for (`standbys#<zone>` for
  the census, `shard#<n>`, `replacement#<n>`, `page#<n>#<page>` or
  `volume#<id>`) and the fault the store exchange returned. The fault is
  the error code of a 4xx reply without its `#` namespace, such as
  `AccessDeniedException` for a role without `dynamodb:GetItem`,
  `ProvisionedThroughputExceededException` or `ThrottlingException` for a
  throttle, `ResourceNotFoundException` for a name under which the store
  found no table at that read, `ExpiredTokenException` for credentials
  the store read as expired, and `InvalidSignatureException` or
  `UnrecognizedClientException` for a request whose signature, date or
  key the store refused; or `Unsent`, a
  call that ended before its first request byte, at the credential read or
  at the connect; or `Transport`, a call that may have reached the store
  and ended at its 1 s deadline, in transport, or with a 5xx or another
  reply the client cannot use. An error code that is itself spelled
  `Transport` or `Unsent` prints with its `#` ahead of it, as `#Transport`,
  so the bare words name the exchange's own faults alone. Where a call of
  the tick ended before a
  complete reply, the line ends with the first such call, as
  `; the first call that ended before a complete reply: Fault { action: "GetItem", stage: <stage>, step: <step>, kind: <kind>, elapsed: <time> }`,
  whose `stage`, `step` and `kind` read as at a start
  ([Name service and network path](#name-service-and-network-path)); a
  reply that carries an error code is a complete reply and adds no such
  words. Each call the service loses fails a store read of the same tick,
  so a lost call is named on that line and on no other.
  The tick's duration gives one bound: a tick shorter than one
  second for each read the line counts rules out that every counted read
  ran to its deadline. A longer tick shows neither a silent store nor a
  slow one, and the count holds the failed reads of every fault.
- `instances` and `volumes`: the first failure the zone listing met, in
  the forms [Verdict output](#verdict-output) lists, with
  `DescribeInstanceStatus` as the action of the instance listing. An
  instance row whose zone field is present and is not the configured
  zone's name ends the instance listing as a row it cannot read: the
  listing reads `Unlisted`, and the line names the row by its place,
  `item <n> of DescribeInstanceStatus is a row the listing cannot read, or one that differs from an earlier row of its volume or instance`.
  A row with no zone field passes this check. A
  source that returned `Unlisted` and kept no failure reads
  `the listing failed and names no cause`. A listing that returned its
  rows and that the loop's read then refused prints no line.

A line holds a key, an action, a fault and, for the store, the first lost
call's action, stage, step, I/O kind and time, and no record value and no
reply body. The loop's decisions read a failed store read as `Unavailable`
and a failed listing as `Unlisted`, with or without the line. `status.json`
carries the store's fault in the `error` of each row that reads
`Unavailable`, where the tick's failed store reads returned one fault
([Status output](#status-output)); the sealed status carries no fault.

One rule places each line of a run on standard error against the tick's
publish. A line that names what a tick's survey read, or how long the
tick took, stands behind that tick's
publish: the lines of this section, the `admitted` line of a directory,
the lines on a refused report ([Refused reports](#refused-reports)),
the line on a looked-up record that does not decode
([Undecoded lookups](#undecoded-lookups)),
the line of a refusal by succession, and the tick's timing lines other
than the gap line. The line of a directory file that fails a check, names
another zone or could not be read stands there as well, behind the tick's
number and ahead of the tick's status line: the run holds it from the
reread that opens the tick to the tick's publish. A tick that a failed
read of the clock ends publishes
nothing and names its failed sources, and behind them a refusal by
succession, ahead of the run's exit. Every other
line whose fact the run holds ahead of the tick's
survey, or that names no read of the survey, is written where the run finds
the fact, ahead of that publish. There are four: the line of the times in
force and the line of the opened table
([Configuration file](#configuration-file)), each once, behind the table's
open and ahead of the first tick;
the gap line, at the tick's start; and
`the tick's status did not seal: <error>`, behind the tick's reads and
ahead of its publish. The run writes each line in the loop's thread
([Tick timing](#tick-timing)), so a standard error that nothing drains
holds the loop at the line it writes: at one of those four the tick's
status is not yet published, and at a line behind the publish the tick's
files are in place. Under the unit the journal drains the stream.

## Refused reports

The loop asks its report source for each zone host's latest report, by
host, and checks the bytes it gets under the report key the directory
holds for that host. Behind a tick's status line the run names on standard
error each host whose refusal began, changed or ended on that tick:

```text
kestrike-reconciler: tick 7: report of host 12: refused (Tag), not verified under the report key the directory holds for that host; the loop keeps the last report it accepted from the host
kestrike-reconciler: tick 9: report of host 12: this tick's read of it refused none
```

- The first line prints on the tick that first refuses a host's report,
  and again on a tick that refuses it under another name, as
  `Schema { found: 7 }` behind `Tag`. A refusal that stands prints once,
  also where the host seals a new report for every tick. The names are
  those of `ReportError` in `crates/kestrike/src/failover/report.rs`:
  `Length`, `Magic`, `Schema { found: <n> }`, `Writer`, `Tag`, `Flag`,
  `Field`, `SecondOwner(<rule>)` and `Duplicate`. `SecondOwner` refuses
  the part of a volume's second owner behind the entries: its place
  (`Entry`, `Order`), the count of its volume's ranges (`Ranges`), its own
  range (`Index`) or its shard (`Shard`).
- The second line prints on the first tick whose read of that host's
  report the source answered and the loop did not refuse: the loop
  accepted a report, read the last report it accepted once more, or the
  source held none. A read that the source left unanswered and a tick
  that read no directory print neither line and leave the refusal as it
  stands, so the second line closes what the first opened.
- The host is the one the loop asked the source for. `Length`, `Magic`,
  `Schema`, `Writer` and `Tag` refuse the bytes at or ahead of the tag's
  check, and the line reads `not verified`: such bytes show nothing of who
  sealed them, so the line names the directory's host whose read returned
  them and no sender. `Flag`, `Field`, `SecondOwner` and `Duplicate` refuse
  bytes whose tag verified under that host's key, and the line reads
  `verified`.
- `Duplicate` is a report the loop cannot order behind the ones it
  accepted from the host: its sequence stands at or below the highest the
  loop accepted from its boot, as a source that serves an earlier report
  again gives, or it comes from a boot the loop does not keep and was
  sealed at or before the earliest seal time of the four boots it keeps
  (`BOOTS`). A host whose wall clock stepped back behind its kept boots
  seals such reports from its next boot on, until its clock passes that
  time. A read that returns the last accepted report once more is no
  refusal. No count of the status holds a `Duplicate`,
  `zones.events.refused` counts every other name, `SecondOwner` under
  `field`, so this line is its record.
- The run holds one refusal for each host of the zone that the directory
  it last admitted lists. A host that a later directory lists no longer
  leaves that set with no line; no directory the loop admits drops a
  listed host (`Directory::succeeds`).

The service's own report source answers `Unreachable` for every host, so
the service prints neither line until a report source reaches it. A line
that standard error refuses ends nothing, as the lines of
[Failed reads](#failed-reads).

## Undecoded lookups

The lookups and the count of unnamed volumes
([A tick that runs over](#a-tick-that-runs-over)) read records that
belong to no shard row: the record of a listed volume that no read
shard's records name, and the receipt of a shard that the directory no
longer lists. Where the store answers such a read with bytes that do not
decode, no row of `status.json` names the record. Behind the tick's status
line, and behind the lines on a refused report, the run names it on
standard error:

```text
kestrike-reconciler: tick 7: looked-up record volume#vol-0f does not decode (Version); read it with kestrike-record 'volume#vol-0f'
kestrike-reconciler: tick 9: 5 looked-up records do not decode: volume#vol-0a (Version), volume#vol-0b (Version), volume#vol-0c (Version) and 2 more; read each with kestrike-record, the first as kestrike-record 'volume#vol-0a'
kestrike-reconciler: tick 10: 2 looked-up records do not decode: volume#vol-0d (Version), replacement#3 (Length); read each with kestrike-record, the first as kestrike-record 'volume#vol-0d'
```

- The key is the item's `pk`, the key `kestrike-record` takes. The word
  in parentheses is the decoder's `CodecError`
  (`crates/kestrike/src/failover/records.rs`), which a shard row prints as
  `Codec(<word>)`. The line holds no byte of the record: `kestrike-record`
  on the item's bytes prints the format field that a `Version` refusal
  met
  ([reading a store record](../runbooks/failover/README.md#reading-a-store-record)).
- A record is named once, and again on a tick that reads it under
  another word. A tick that reads records that no line has named prints
  one line. It names at most three of them in key order, volume records
  ahead of receipts, volume ids of one length by their characters and
  receipts by their shard number, and counts the others; the number that
  opens the line counts all of them. The run remembers the records a line
  named and none that it counted, so each later tick that still reads
  counted records names the next three: the five records above are named
  by the lines of two ticks, and 300 by the lines of 100. A record that a
  line counted and that decodes by the next tick is named by no line.
- The run forgets a record on a tick whose `complete` holds `store` and
  `volumes` and whose lookups read it otherwise or not at all, so a record
  that stops decoding again after that is named again. A tick that read no
  directory, a failed volume listing and an unanswered lookup leave the
  run's memory as it stands. The run prints no closing line: the decoder
  on the same key says whether the record decodes now.
- While such a record stands, a lone lost volume reads `LossUnconfirmed`
  and the volume whose record does not decode counts nothing beside a
  loss ([Status output](#status-output)).

## Verdict output

`verdict` prints its lines on standard output, each value under its variant
name, as `status.json` prints the loop's values. The first line:

```text
kestrike-reconciler: verdict zone=<zone> name=<name> volumes=<complete|incomplete> observations=1 loss_run=<k>
```

A complete read adds ` listed=<n>` to that line. `<zone>` is the zone's
number and `<name>` its `name`, whose volumes the listing named. `volumes` is the loop's completeness of a volume read, in one word
for both describe actions: `complete` when the listing's result is whole and
names each volume in one form, the read behind `complete.volumes` of a tick:
the command and the loop's tick make it through one function, the one that
feeds a listing to a volume memory (`volume_read` in
`crates/kestrike/src/failover/zone_loop/observe.rs`, with the form test
`one_form` inside it). A
listing names a volume in one form when every row it holds for the volume
states the same state and status, the same attachment entries in any order,
the same capacity and the same layout. An attachment entry is the
`instanceId` text of one attachment record of the volume and nothing else of
the record: its state, device and time are no part of the entry. Rows that
repeat one form count as one volume, and two rows that differ name the
volume in two forms. `<k>` is
the number of consecutive complete observations of state `error` that the
loop needs ahead of `Lost`, `loss_run` of the
`loss_ticks` the command loaded
(`crates/kestrike/src/failover/zone_loop/evidence.rs`): an `error` row
counts under every status, `InsufficientData` included. `<n>` counts the volume
lines.

For a complete read one line follows for each listed volume:

```text
volume=<id> state=<state> status=<status> verdict=<Available|Impaired|Lost|none>
```

The lines stand in the order the loop's volume memory keeps its volumes
(`VolumeId`): a shorter ID ahead of a longer one, and IDs of one length in
the order of their bytes. A plain text sort of the IDs can give another
order where the IDs differ in length.

`<state>` is `Creating`, `Available`, `InUse`, `Deleting`, `Deleted` or
`Error`, and `<status>` is `Ok`, `Warning`, `Impaired` or
`InsufficientData`. The verdict is the health value the loop's volume memory
holds for the volume at one observation (`VolumeMemory::health`), or `none`
where it holds no value. A volume in state `Error` reads `Impaired` under
every status. A volume in state `InUse` or `Available` reads
`Available` under `Ok` and `Impaired` under `Warning` or `Impaired`; a volume
in state `Creating`, `Deleting` or `Deleted` reads `Impaired` under each of
those three statuses; and every state but `Error` reads `none` under
`InsufficientData`. The zone filter selects
the account's volumes of every workload, so the lines name each volume
`DescribeVolumes` lists for the account in the zone and not the cache's
alone. `DescribeVolumeStatus` gives those volumes their status, and a
status row for a volume the first listing does not hold adds no line. An
incomplete read prints the first line and no volume line on standard
output: a failed call or credential read, a denial, a reply the listing
cannot use, the `pages` stop, the deadline and a volume named in two forms
all read `volumes=incomplete`. On standard error it prints one line,
`kestrike-reconciler: the volume listing: <failure>`, where `<failure>`
names the first failure of the listing, behind which the listing sent no
further page:

| `<failure>` | What ended the listing |
| --- | --- |
| `<action> failed at Credentials after <time>: <kind>` | The read of the instance role's credentials failed ahead of that page's request, which did not go to EC2; an earlier page of the listing can have. [Credential read](#credential-read) lists the kinds. |
| `<action> failed at Connect (step: <step>) after <time>: <kind>` | The call ended ahead of its first request byte: a name lookup, a connect or a TLS handshake failed, or the listing's deadline had passed. `<step>` names the part of the connection's setup the call ended in, `lookup`, `connect`, `handshake` or `unknown-issuer` ([Name service and network path](#name-service-and-network-path)); a line that reads `failed at Connect after <time>: <kind>` names none. |
| `<action> failed at Exchange after <time>: <kind>` | The request may have reached EC2 and no whole reply arrived. `timed out` is the listing's deadline; `connection reset` and `unexpected end of file` are a reply that broke off. |
| `<action> answered HTTP <status> with the code <code>` | EC2 refused the request. `<code>` is the error code of its reply, such as `UnauthorizedOperation` for an action the role lacks, `RequestLimitExceeded` for a throttle, `AuthFailure` for credentials EC2 could not validate and `RequestExpired` for a request time outside the window EC2 accepts. |
| `<action> answered HTTP <status> with no error code` | A reply of another status whose body holds no EC2 error code of at most 64 letters, digits and periods. |
| `<action> answered HTTP 200 with a reply the listing cannot use` | The body is no one document of the action, holds no set of items, or carries a continuation token that is malformed or already followed. |
| `<action> holds a further page behind the page bound of <pages>` | The `pages` stop: the action needs more pages than the `pages` the command loaded. |
| `item <n> of <action> is a row the listing cannot read, or one that differs from an earlier row of its volume or instance` | The `<n>`th row of the action's replies, counted from 1 across its pages: a volume ID, a state, a status, a size or a tag set outside the forms the listing reads, in a volume row or a volume status row a zone field that is present and is not the configured zone's name, or a second row that names the volume in another form. |

`<action>` is `DescribeVolumes` or `DescribeVolumeStatus`, `<time>` is the
time from the start of that page's request, and `<kind>` is the operating
system's or the transport's error kind in words. The line names what the
run's own read met. A listing that returned its rows and that the loop's
volume read then refused, for a volume the rows name in two forms, prints
no such line. Step 2
of `docs/runbooks/failover/RB-control-plane.md` holds the reads that stand
beside it. Where standard output refuses the run's lines, the run prints
`kestrike-reconciler: standard output: <error>` on standard error, a
complete read exits 1 and an incomplete one keeps its 5; `listed=<n>` tells
a reader of the output whether it holds every
volume line.

The command has two limits:

- One observation a run. The loop reads `Lost` only behind `loss_run`
  consecutive complete observations of state `error`,
  two at the least, and the command keeps no count from one run to the
  next: a kept count would be a write. A volume in state `error` therefore
  prints `Impaired`, whatever its status reads, and no run prints
  `Lost`. The count that reaches `Lost` runs in the service's loop alone.
  The shard's row of `status.json` shows the plan the loop made, which can
  stand ahead of a loss: read it as
  [RB-route-device](../runbooks/failover/RB-route-device.md#decision-table)
  reads it, beside that guide's joined volume listings and the shard's
  record.
- `InsufficientData` covers two cases. The volume listing returns one result
  for both describe actions, and a listed volume that the status listing
  leaves out reads `InsufficientData` as a volume the provider reports so
  does. The read stays complete and the verdict is the same for both: `none`
  in every state but `Error`.

The command reads the volume listing and nothing else: no instance, no host
report and no store record. It judges no shard, since a shard's judgement
needs the store, and it shows nothing of the instance listing. It adds no
wait and no retry to the listing's own bounds: each describe action reads
at most `pages` pages, and both share the listing's one 10 s deadline.

A run is a process of its own, and its read is not a running service's. It
loads the configuration file as it stands at the run, where the service
keeps the region, the zone name, the `pages` and the `loss_ticks` it loaded
at its start. It holds no credentials at its start, so its one read begins
with a read of the instance role's credentials through IMDSv2, for which it
waits at most 500 ms, and once more as long where that wait ends ahead of
the read ([Credential read](#credential-read)). The service signs with the credentials it holds for as
long as the host's wall clock reads them unexpired: once less than 10
minutes of their lifetime remain (`REFRESH_MARGIN` in
`crates/kestrike-aws/src/credentials.rs`), a read first attempts one refresh
under its deadline, unless the client's last refresh began less than 5 s
before on the host's wall clock (`REFRESH_SPACING`): the reads of those
5 s sign with the held credentials and send the metadata service nothing,
so a tick of many store reads waits for at most one refresh of each
client. Where that refresh fails, it signs with the held
credentials still if a reading taken behind the refresh finds them
unexpired, and sends no request if it finds them expired. A run and a tick
of the service can therefore differ with no change at the provider between
them.

## Credential read

A call reads the instance role's credentials when its client holds none,
or when the ones it holds have under 10 minutes left, unless the client's
last read of them began less than 5 s before on the host's wall clock or
ran under the same deadline, as the pages of one listing do. Each of the
service's three clients holds its own credentials, and a call with none
held always reads them, so the 5 s hold for held credentials
alone. The read is three requests to the
instance metadata service at 169.254.169.254, port 80: one IMDSv2 session
of 60 s (`PUT /latest/api/token`), the role listing
(`/latest/meta-data/iam/security-credentials/`) and the listed role's
document. With no credentials held the call waits for the read for the
shorter of 500 ms and the time the call has left; with unexpired
ones held it waits the shorter of 500 ms and half the time the call has
left. The read has a bound of its own: each of its three requests ends
inside 500 ms, the read starts none later than 1 s after it began, and so
it ends inside 1.5 s. A client runs one read at a time. A read that
outlasts its call's wait runs on to that bound, and the client's next
call takes the credentials it read where the clock reads them unexpired.
A call that needs credentials while that read still runs waits for it
inside its own wait, and starts a read of its own inside the same wait
where the one it waited for fails. So a metadata service that takes
200 ms a request ends a client's first call with `TimedOut` and serves
the calls behind it. Two callers make that next call themselves, once. A
zone listing whose call ends so sends the page as a second call under the
listing's one deadline. The table's open sends its `DescribeTable` a second
time, at once, where the first call ended before a complete reply at any
stage, with a 5xx reply, or with a 4xx reply whose code names a throttle.
So an open sends two calls at the most, each under a deadline of 1 s, and
one whose two calls both ran to their deadline had ended 2.11 s behind the
run's start (three runs against a stand-in that held its reply). Where the
second call opens the table, no line names the first call's failure. Under that metadata
service a start's open therefore reaches the store, and a `verdict` run's
listing and a run's first two listings send their pages. A credential read that ends later than 1 s after it began
ends the second call with `TimedOut` too, and the line that names it
counts its time from that second call's start. While the metadata service
is that slow, every start exits 1 and every `verdict` run exits 5. No other end of
a page is called again. Every other end of an open's first call ends the open: a
4xx reply with another code, a reply below 500 with no code, and a reply of status
200 that fails a check. A tick's store read is one call. Neither a client's end nor the process's exit waits
for a running read, and the exit ends it. A read that fails with unexpired ones held leaves them in use where
the clock still reads them unexpired behind the read, and prints no line.
A read that fails with none held, or behind which the held ones read
expired,
ends its call at stage `Credentials` with the read's kind, and the call
sends nothing. At a start that call is the table's open, or its second call, so the run exits 1
with
`store table "<table>" at <host>: DescribeTable call failed: Fault { action: "DescribeTable", stage: Credentials, kind: <kind>, elapsed: <time> }`
and the unit starts it again every 75 s. A zone listing's line
([Failed reads](#failed-reads)) and `verdict`'s line
([Verdict output](#verdict-output)) print the kind in words, as
`<action> failed at Credentials after <time>: <words>`.

Four answers of the metadata service have a kind of their own. The option
names are those of the instance's metadata options
(`aws ec2 describe-instances --query 'Reservations[].Instances[].MetadataOptions'`):

| `kind`, and its words | What the read met | What the read needs of the instance |
| --- | --- | --- |
| `PermissionDenied`, `permission denied` | A request got status 403: the metadata service is turned off for the instance, or it refuses the request. | `HttpEndpoint` reads `enabled`. |
| `InvalidInput`, `invalid input parameter` | A request got status 401: the service did not accept the session token the read opened, which it answers for a token that is invalid or has expired. | A session the service keeps for the read: the next read opens a new one, so a kind that repeats goes to the service's owner with the line. |
| `ResourceBusy`, `resource busy` | A request got status 503, the service's answer to a request it could not complete and asks for again, or 429. | Nothing of the options: the service limits the requests an instance sends it, and the next read asks again. |
| `TimedOut`, `timed out` | The read did not end inside the call's wait: a request got no answer, or the answers came late. Credentials that arrive behind the wait serve the client's next call. | `HttpPutResponseHopLimit` covers the hops between the instance's interface and the service's process: EC2 sends the session's answer across at most that many, 1 by default, so a process one hop behind the interface, as in a container, gets none. |

Every other failure keeps the kind of its own error: `NotFound`
(`entity not found`) for status 404, an instance with no role or a listed
role with no document; `InvalidData` (`invalid data`) for another status,
a response outside the client's HTTP framing, a listing with no role, with
more than one or with a name that is no single path segment, or a document
without `Code` `Success`, its three key fields and an `Expiration` still
ahead of the host's wall clock; `ConnectionRefused` or `NetworkUnreachable` where nothing listens
at the address in the service's network namespace; `FileTooLarge` for an
answer above 64 KiB; and `WouldBlock` (`operation would block`) where no
refresh thread of the client can take the read: the unit's task limit let
none start, or each of the client's two refresh threads was still in a
read. A state of the instance in this list stands until someone changes
the instance, and each restart ends the same way until then. One reading
of `InvalidData` is no state of the instance: the read holds a document's
`Expiration` to the host's wall clock, so a host whose clock runs ahead of
it reads a sound document so, at each call of each client, and the call
ends ahead of any handshake that could read `expired`. Beside a line of
that kind, read `date -u` on the host against a trusted source.

A kind of the table names the service's answer only where a request got
one. A request that fails at its connect or its write keeps the operating
system's kind (`kind` in `crates/kestrike-aws/src/credentials.rs`), and
the line carries the kind and no status. `PermissionDenied` is therefore
also the kind of a connect that the host's kernel refuses with `EACCES` or
`EPERM`, which connect(2) gives for a local firewall rule, and `TimedOut`
the kind of a connect that gets no answer. For those two kinds read the
host's own packet filter and routes beside the instance's metadata
options.

## Deployment

`crates/kestrike-reconciler/kestrike-reconciler.service` runs `run`
as the user `kestrike-reconciler` with the configuration at
`/etc/kestrike-reconciler/config.json`, whose `state` names
`/var/lib/kestrike-reconciler`. A first deployment on a host goes in this
order.

First, while the executable stands at a path that no unit starts, read the
schema it seals with `--version` and make the check of
[The sealed status's schema](#the-sealed-statuss-schema), which the status
reader entry of
[RB-activation step 11](../runbooks/failover/RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)
holds as a step. The check stands ahead of the install: the unit's next
start runs whatever file stands at the path its `ExecStart=` names, a
restart by the service manager among them. A zone's first start has no
running service, so the check is not waived and the install waits for the
evaluator's reader. The same entry stands ahead of each later install of
another file at that path, an upgrade or a rollback of the executable among
them.

A host that has never run the service holds no user of the unit's name.
Make the user and its group ahead of every act below, since the unit names
both and each command below that runs as the service's user names it:
`useradd --system --user-group --no-create-home --shell /sbin/nologin kestrike-reconciler`.
Then provision the unit's hold file as
[the runbooks' parameters](../runbooks/failover/README.md#parameters) state
it, since the install below takes the unit's lock on that file.

That `useradd` line was not run as root over a host's account files. Run
under `--prefix`, over the four account files of an empty tree, `useradd`
of shadow-utils 4.9 exits 0 on it and writes one line into each of
`passwd`, `group`, `shadow` and `gshadow`: a system user and a group of
the one name, the shell `/sbin/nologin`, a locked password, and no home
directory made.

On a host that takes a zone over from another host, two acts come ahead of
the install. First stop and disable the unit on that host, or show that host
gone: the state directory's lock holds one process to one directory, and it
keeps no second host's loop off the zone. A loop that runs on there under
the same `writer` shares the new loop's series
([Status output](#status-output)). Ahead of the first act there,
provision the new host's hold file as
[the runbooks' parameters](../runbooks/failover/README.md#parameters) state
it: a restore that meets this takeover's hold writes its own hold into that
file, and the enable below reads it. Ahead of that act as well, make on
the new host the census that the six rows below state, and go on only
where it passes there. Then take the former host's unit lock
and read its holds, as
[step R1 of RB-store-degraded](../runbooks/failover/RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore)
takes the lock, cuts a torn tail and reads them. Where that lock is not
taken,
[the same step](../runbooks/failover/RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore)
states the listing that finds its holder, and how a run ends a lost shell
of its own that still holds it. A takeover that cut bytes
it did not write goes no further until `{escalation_store}`, the contact
that step sends their copy to, has answered on them. Take nothing over
while a hold of another run stands for the unit. A restore's hold keeps
every reconciler of its table stopped, and a start on the new host is one:
that hold has ended where the file carries the `end` line of its run, and
until then the takeover waits with the lock released, since that run
writes its `end` line under it, and reads the holds again under the lock
behind the wait. A standing hold whose `<run>` word opens
with `to:` is a takeover's, and a takeover goes on under its own word
alone, from a lost shell as well: a run that finds such a line of another
run stops there, and so does a run that finds a `watermark` in the new
host's state directory that it did not copy there. It changes nothing on
either host and escalates as stated below for a takeover that was cut.

With no hold of another run standing, make the disable and the stop as
that step makes them, under that unit's lock, with that step's `hold` line
ahead of the disable and its `held` line behind the stop, the sync of the
removal, the read-backs and the reads of the unit's other start paths,
and take nothing over where a line is not shown written, where those reads
list a unit that can start it or where they were not made: a run whose
`hold` line is not shown written disables and stops nothing. The takeover's
`<run>` word is `to:<host>:<login>-<time>`: it opens with `to:`, the new
host's name as the fleet's records hold it, which holds no `:` and no
space, and a second `:`, ahead of the login and the start time that
every run's word holds. No login holds a `:`, so the file tells a
takeover's hold from a restore's, and a restore that reads the line takes
the named host's unit into its target, as that step states. The takeover
writes no `end` line, and no run writes a line under another run's word.
Its hold stands on that host from then on, in the
file that a restore's hold stands in, so each start that reads the unit's
holds there starts nothing, the starts of
[step 3 of RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service)
and the rollback of step R1 among them. The hold stops the starts that
read it. A boot of an enabled unit and a start by a person read no hold,
which is why the disable and its sync stand beside it. The hold shows that
this unit starts nothing. It does not show that the named host runs the
zone, since the line is written ahead of that host's first start.

The takeover has one road, the acts of these paragraphs in their order up
to the enable below, and its own run alone goes on it. A takeover that is
cut, or whose maker leaves, leaves the former host held and the new host
with no enabled unit, or, where the cut fell between the enable and the
start that `enable --now` makes behind it, with a unit that reads
`enabled` and never ran. Whoever finds that state, a standing hold on the
former host whose word opens with `to:` beside a named host whose unit is
absent, reads `disabled`, or reads `enabled` with no run in its journal,
changes nothing on either host: no line, no
unit and no file. They escalate to `{escalation_owner}` of
[the runbooks' parameters](../runbooks/failover/README.md#parameters) with
the lines of both hosts' hold files, the `systemctl is-enabled` and
`systemctl is-active` words of both units, and each host's `watermark` by
its `sha256sum` line or the words that none stands there. This guide holds
no further act for that state.

The stop of the unit ends the unit's process alone, and a `run` that a
person or another unit started there over a configuration of the zone
surveys the zone as well. So behind the stop make a census of that host:
the six rows below, in their order, each a command with the one reading
that counts. A row that cannot be read as stated holds the takeover, which
waits and names the row in its record. The same six rows are made on the
new host, ahead of the first act on the former host and once more as
part 5 of the last read below: a run of the zone that stands there over
another state directory holds that directory's lock, which the new
unit's start does not meet, and no read of the former host shows it, so
the unit enabled there would be a second loop beside it. The census of
the new host passes by the rule below. Once its configuration names the
zone, the unit `kestrike-reconciler` there is a service of the zone
under that rule: it reads back `disabled` and `inactive` or `failed`,
and it stands under no hold. A run of the zone that the census shows
there, and a
service of the zone that does not read back so, is ended as the
paragraphs below end one on the former host, and the census is made there
again.

1. The managers:
   `systemctl list-units --type=service --all --no-legend --plain --full 'user@*.service'`,
   under the system manager. It exits 0 and prints one row for each user's
   manager that is loaded, `user@<uid>.service`. Each row whose third
   column reads neither `inactive` nor `failed` counts: a row that reads
   `active` is a manager to ask, and a row that reads another word, as
   `activating`, `reloading` or `deactivating`, is a manager between two
   states, whose services can hold or start a run. Read row 1 again for
   such a row, and while it reads so the row is unread and holds the
   takeover. A
   `user@` unit that reads `inactive`
   or `failed` is no manager to ask. Rows 2 to 5 are read under the
   system manager and under each manager to ask, with `--user` as the user of
   that ID.
2. The jobs, under each manager: `systemctl list-jobs --no-legend --full`.
   It exits 0 and prints each unit that has a job, and nothing where none
   has. A unit whose start waits in the queue reads `inactive` in row 3 and
   shows here alone.
3. The services, under each manager:
   `systemctl list-units --type=service --all --no-legend --plain --full`.
   It exits 0, and the rows that count are those whose third column reads
   neither `inactive` nor `failed`: a service that runs, one that waits out
   a restart delay and one whose start is in progress.
4. The unit files, under each manager, one element of its `UnitPath` at a
   time, by the search of step R1's start paths:
   `for d in $(systemctl show -p UnitPath --value); do echo "element $d"; find -H "$d" \( -name '*kestrike-reconciler*' -o -lname '*kestrike-reconciler*' \); echo "find=$?"; grep -D skip -Rl -- kestrike-reconciler "$d"; echo "grep=$?"; done`.
   Each element is read as that step reads it: `find=0` with `grep=0` or
   `grep=1` under it, or the element's own path printed with
   `No such file or directory`, which is an absent element. Every other element is unread and holds the takeover,
   and so does a reply with no `element` line. An `element` line that
   holds a quotation mark or a backslash is unread as well and holds the
   takeover, whatever stands under it: the manager prints a member that
   holds a blank in quotes, the loop splits it into two names, and `find`
   reports each as `No such file or directory`. `-D skip` makes the `grep`
   pass over a FIFO, a socket and a device in a directory: without it the
   `grep` opens a FIFO and waits for a writer. Each path it prints is a
   unit's file, a drop-in directory or a drop-in in one, or a link to a
   unit's file, whose unit is the
   file's or the link's own name, or for a drop-in directory or a drop-in
   in one the name of the
   directory less `.d`. A service among those units goes to row 5 whatever
   its state: a boot link, a timer, a socket or a path unit starts a
   service that rows 2 and 3 read as `inactive`. A printed unit that is no
   service holds the takeover until it is removed, as a second unit, a
   trigger or a link holds a run of step R1.
5. The program of each service that row 2, row 3 or row 4 printed, under the
   manager whose reply printed it: `systemctl show -p ExecStart <unit>`,
   with `--user` as that manager's user for a user's manager. The reply
   holds an `ExecStart=` line. One whose `argv[]` names the program
   `kestrike-reconciler` with its word `run`, or ends with
   `run --config <file>` under another program's name, is a service that
   can start a run. Its zone is read from the file its `--config` names,
   as a process's of row 6 is, only where the service is shown to start
   the reconciler itself. A name shows no program: the file that the
   line's `path=` names is a reconciler executable only where `sha256sum`
   of it prints the digest of a reconciler build that the site's record of
   its installations holds, the installed build's or a kept one's,
   whatever the file is called. A service whose `path=` names any other
   file, one called `kestrike-reconciler` among them, counts as one that
   can start a run, has no zone shown and holds the takeover: a wrapper
   chooses the configuration that it starts the program with, and the
   file that its own arguments name shows nothing of that. A service whose
   `path=` or whose `--config` file cannot be read as stated has no zone
   shown either. Every command of the service is read, and not its first
   `ExecStart=` line alone:
   `systemctl show -p ExecCondition -p ExecStartPre -p ExecStartPost -p ExecReload -p ExecStop -p ExecStopPost <unit>`,
   under the same manager, prints a line for each further command the
   unit holds, as the `ExecStart=` reply prints one for each command of
   that setting. A service has its zone shown only where the two replies
   hold one line in all, its `ExecStart=` line: one with a second
   `ExecStart=` line or a line of the six has no zone shown and holds the
   takeover, whatever that line's `path=` and `argv[]` read. A command
   beside the main one can start a run of another zone from its own state
   directory, also from a service that stands in its restart delay with
   no process for row 6 to read, and the arguments that a reply displays
   do not show which file a command opens. A service that row 4 printed whose
   `argv[]` is neither has no zone shown and holds the takeover:
   its `ExecStart=` can run a wrapper, and another of its `Exec` lines can
   start the program. A reply with no `ExecStart=` line shows nothing
   of the service: a manager that does not hold the unit answers so, with
   exit 0.
6. The processes, last: `ps -ww -eo pid,user,lstart,unit,uunit,args`. It
   exits 0, and each row whose arguments name the program
   `kestrike-reconciler` with its word `run`, and each row whose
   arguments end with `run --config <file>` under another program's name,
   as a run started from a kept file under its digest has them, is a run,
   with its units, its
   start time and its command line. A row of another program that holds
   further words behind the file, as each incarnation of `kestrike-owner`
   holds `--incarnation`, is a process of that program and no run. A run
   has its zone shown, by the rule below, only where
   `sha256sum /proc/<pid>/exe` prints the digest of a reconciler build
   that the site's record of its installations holds, under the name
   `kestrike-reconciler` as under another: every other run is a run whose
   zone is not shown, a wrapper of that name and one that waits between
   two starts of the program among them.

The jobs stand ahead of the services, and the processes last, so that a
start which leaves the queue behind row 2 shows in row 3 or in row 6.
`--full` keeps each unit's name whole, where a listing on a terminal can
shorten it. The census passes where each row was read, row 2 shows no
`start` or `restart` job of a service of the zone or of one whose zone is
not shown, row 6 shows no run
of the zone and none whose zone is not shown, and row 5 shows no service
whose zone is not shown and no service of the zone but one that the
read-back below shows `disabled` and `inactive` or `failed`, with its
other start paths read and empty, the unit `kestrike-reconciler` under
its hold among them.
It shows the processes of its moment and the services of the managers
read: a starter outside them, a scheduled job, a loop in a shell or a
user's manager that starts behind row 1 among
them, is shown by none, and neither is a start that enters the queue
behind row 2 and still waits at row 6. Where one is known the takeover
waits until it is removed.

A `run` loads its configuration once, at its start, and surveys that zone
until it ends. The file that a listed `kestrike-reconciler run` names in
`--config`, read from the process's working directory where the path is
relative (`readlink /proc/<pid>/cwd`), shows the run's zone only where it
is shown unchanged since the process's listed start, by the comparison of
[step 2 of RB-control-plane](../runbooks/failover/RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage)
with that start in the place of the unit's. Read the file, its two change
times and the resolution of its path below `/proc/<pid>/root`, as
`/proc/<pid>/root<path>`, which shows the process's own root directory
and its own mounts: a run in a mount namespace of its own, as a service
with `RootDirectory=` or `PrivateTmp=` or a container has, loaded the
file that stands there, and the same path in the operator's shell can
hold another file or none. `namei` lists that link as `root -> /`, and
it is the one link that the comparison passes. A service of row 5 that
has no process has no such link: its file is read in the operator's
shell only where one reply of
`systemctl show -p RootDirectory -p RootImage -p MountImages -p ExtensionImages -p ExtensionDirectories -p BindPaths -p BindReadOnlyPaths -p TemporaryFileSystem -p InaccessiblePaths <unit>`,
under the manager that printed its `ExecStart=` line, the reply that
[step 3 of RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service)
reads, prints each of the nine with no value and the path passes none of
`/home`, `/root`, `/run/user`, `/tmp` and `/var/tmp`, and a value, or a
path under one of those five, leaves the service's zone not shown. Where such a file states the
zone's number in `zone`, the run is the zone's; where it states another
number, the run is another zone's and stays. Every other listed run, one
whose file changed, was replaced, is reached through a link or cannot be
read among them, has no zone shown: send it no signal and take nothing over
while it runs. A service of row 5 is sorted by the same rule, from the
file its `ExecStart=` names, where row 5 read that line as the service's
one command: a service of the zone is disabled and stopped
as the next paragraph states, whatever its state, a service of another zone stays, and a
service whose zone is not shown, or whose row 5 is unread, holds the
takeover.

A run of the zone that a service owns is ended through that
service's manager, since a signal to its PID leaves the unit's restart
policy in force: `run` exits 0 on `SIGTERM`, and a unit with
`Restart=always` starts it again after its `RestartSec`, a time in which a
listing shows no process. The owning service is the `uunit` column's unit
where that ends in `.service`, a unit of a user's manager, and
else the `unit` column's where that ends in `.service` and is no user's
manager (`user@<uid>.service`). The manager of a `uunit` is the one that
the row's `unit` column names, `user@<uid>.service`, which `ps` takes from
the process's cgroup as `cat /proc/<pid>/cgroup` prints it, and the
manager's user is the user of that ID. The row's `user` names the
process's user, and a unit can run its process under another user than
its manager's. A row whose unit is a scope, a login
session's `session-<n>.scope` among them, has no owning service, and a row
that shows neither holds the takeover. Disable and stop the owning service,
and each service of the zone that row 5 found, whatever its state
(`sudo systemctl disable <unit>`, then `sudo systemctl stop <unit>`; for a
`uunit`, as its manager's user, both with `systemctl --user`), write the
removal out as step R1 writes the unit's, by `sync -f` on the directory of
each link that the `disable` printed as `Removed`, make for it
the reads of the other start paths that step R1 makes for the reconciler's
unit, under the manager that owns it: for a `uunit` each `systemctl`
command of those reads takes `--user` as its manager's user, and `UnitPath`
then prints that manager's directories, where without `--user` the system
manager answers for a unit it does not hold. Read the service back under
the same manager, with `--user` as
its manager's user for a `uunit`, since the system manager answers
`LoadState=not-found` for a unit of a user's manager whatever its state:
`systemctl show -p LoadState -p ActiveState -p UnitFileState <unit>` prints
`ActiveState=inactive` or `ActiveState=failed` beside
`UnitFileState=disabled`, or beside `LoadState=not-found` and an empty
`UnitFileState` for a transient unit, which its stop removes. Any other
reply holds the takeover. The hold file is the unit
`kestrike-reconciler`'s alone: a service of another name takes no hold,
and no runbook step starts one, so name each service disabled here in the
takeover's record with its manager. For a run of the zone that no service owns, immediately ahead of
the signal read that row again
(`ps -ww -o pid,user,lstart,unit,uunit,args -p <pid>`), and only where its
start time, its units and its arguments equal the listed ones send
it `SIGTERM` (`kill -TERM <pid>`), which `run` takes as a stop behind its
tick in progress. Then, behind the last stop and the last signal, make the
census once more, its six rows in their order, and take nothing over until
it passes as stated above. The copy of the watermark waits for a census that passes. Then bring
that host's `watermark`, as its
last run left it, into the new host's state directory, owned by the
service's user with mode 0600 in a directory of mode 0700, and run no
`init`: `init` records an empty watermark, and a run over an empty watermark
accepts a store that has gone back to any version. Make the file there as
a file of its own, from a copy that stands outside the state directory:
`install -o kestrike-reconciler -g kestrike-reconciler -m 0600 <copy> /var/lib/kestrike-reconciler/watermark`.
A copy written there through a pipe or by `dd` takes its mode from the
shell's umask, a copy that root wrote belongs to root, and `ln` and `ln -s`
make no file of its own. A start refuses each with exit 4, on the line that
[Exit codes](#exit-codes) gives a `watermark` of another owner or mode or
with a second name, or on
``the file `watermark`: `` with an error of the operating system behind it,
and it refuses a directory of another mode than 0700 on the directory's
line. Each such file holds the former host's bytes, so its digest reads as
a sound copy's does. Read the file and its directory back, and make the
file again where either reads otherwise:
`LC_ALL=C stat -c '%U %G %a %h %F' -- /var/lib/kestrike-reconciler/watermark` prints
`kestrike-reconciler kestrike-reconciler 600 1 regular file`, and
`LC_ALL=C stat -c '%U %G %a %F' -- /var/lib/kestrike-reconciler` prints
`kestrike-reconciler kestrike-reconciler 700 directory`. A `run` over a state
directory that holds no watermark exits 4, and its line says the same:
``no watermark is recorded; run `init` only for the first reconciler the zone has had, and bring the recorded watermark into a directory whose zone has run before, on this host or another``.
An executable of an earlier build prints
``no watermark is recorded; run `init` for a new state directory`` there, with
other words behind it, and the rule for it is this paragraph's: a host
that takes a zone over runs no `init`.
Bring that host's `status.sealed` the same way, as its last run left it,
as a file of the service's user with mode 0600:
`install -o kestrike-reconciler -g kestrike-reconciler -m 0600 <copy> /var/lib/kestrike-reconciler/status.sealed`.
The new host's first run reads the seal stamp in it and seals above it
([Status output](#status-output)). A new host that starts without the file
prints
`the state directory holds no status.sealed, so this run's seals carry the wall clock's reading`
and seals by its own clock: where the former host's last four runs sealed
above that clock, under a clock that ran ahead or behind the line
`... so each seal carries <f> us until the clock passes it` of a run that
followed its correction, a verifier refuses each status of the new host as
`Duplicate` until the new host's clock passes the lowest stamp it kept. A
copy that belongs to another user, or that grants its group or others a
permission, starts the same way, behind
`the state directory's status.sealed could not be read (<error>), ...`.
Where the former host is gone,
or no copy of its `watermark` is shown to hold every mark its runs raised, start nothing and
take step W1 of `docs/runbooks/failover/RB-store-degraded.md`, which keeps
the service stopped until a copy is proved and two persons agree.

Then install the executable as `/usr/local/bin/kestrike-reconciler`, the
path the unit's `ExecStart=` names, and the unit file as
`/etc/systemd/system/kestrike-reconciler.service`, by
`install -m 0644 <the unit file> /etc/systemd/system/kestrike-reconciler.service`.
On a first deployment the unit file goes first, and
`systemctl daemon-reload` behind it, ahead of the executable: the status
reader entry takes the executable's path from
`systemctl show -p ExecStart kestrike-reconciler`, and a service manager
that holds no unit of that name prints no line for it. Behind the two
commands that reply holds `path=/usr/local/bin/kestrike-reconciler`, and
`systemctl show -p LoadState -p ActiveState -p UnitFileState kestrike-reconciler`
reads `loaded`, `inactive` and `disabled`: neither command enables or
starts the unit. Both replies were read under a user's manager of systemd
252, with the unit file in that manager's directory; under the system
manager the two commands were not run.
The status reader entry
of that step states the install of the executable, from the staged copy
that root makes beside the path to the digest read at the path ahead of
any start: follow it there. On a zone whose gate is open the entry also
compares the staged executable's declared format set with the release's
target and with the builds of the zone's hosts ahead of the rename, and a
comparison that fails or cannot be read holds the install.

A first deployment then makes the input files, ahead of `init`, which
reads each of them. The directory of the configuration file belongs to
root, and the directory of the directory file to the service's user, who
makes the candidate and the kept copy of an edit in it:
`install -d -o root -g root -m 0755 /etc/kestrike-reconciler` and
`install -d -o kestrike-reconciler -g kestrike-reconciler -m 0700 /etc/kestrike-reconciler/directory`.
The configuration file is a file of root's with mode 0644: the service's
user reads it, and a file that this user cannot read ends `check`,
`verdict`, `init` and `run` at exit 2 with
`configuration file: the reopen of the checked file through /proc/thread-self/fd: Permission denied (os error 13)`.
The status key file takes its owner and its mode from the command that
makes it, so that the key stands at that path at no moment in a file that
another user can read:
`install -o kestrike-reconciler -g kestrike-reconciler -m 0600 <the file that holds the key> <the path that status_key names>`.
The file that holds the key is the shell's own. Write it under
`umask 077`, so that it is a file of its user alone from its first byte,
and remove it behind the `install`.

[Configuration file](#configuration-file) and
[Directory file](#directory-file) each hold one whole example of their
file, with this section's paths and the status key file at
`/etc/kestrike-reconciler/status.key`.

The directory lock file is the operators' file: the service opens it at
no point. Part 1 of
[the edit](../runbooks/failover/README.md#editing-the-directory-file)
opens it for append in the operator's shell, and `install` takes the lock
through that descriptor, which part 5 hands it as standard input, so the
service's user needs no permission on the file. The file stands in a
directory of its own, `/var/lib/kestrike-directory-lock` in this guide's
commands, which root makes for the operators' group:
`install -d -o root -g <the operators' group> -m 2775 /var/lib/kestrike-directory-lock`.
Root and that group's members alone make or replace an entry there, and
the path of the configuration file does not pass it, as
[the lock's rule](../runbooks/failover/README.md#the-lock-and-the-names)
asks. Every other user searches it, the service's user among them:
`install` reads the lock's name there, also where it is handed the
descriptor, and in a directory that its user cannot search it ends at
exit 2 with
`the lock file <path>: Permission denied (os error 13); nothing was put in place`.
The directory stands on a file system that a boot keeps: under `/run`,
which systemd mounts in memory, a boot removes it, and part 1 of each
edit behind that boot fails until root makes it again. An operator of
that group then makes the file, ahead of the zone's first file:

```sh
( umask 007; set -o noclobber; : > /var/lib/kestrike-directory-lock/kestrike-directory.lock )
```

The file takes mode 0660 and, by the directory's set-group-ID bit, the
directory's group, so part 1 of each operator's edit opens it. Run again,
the command fails with `cannot overwrite existing file`, exits 1 and
leaves the file as it stands, so a lock that a shell holds on it still
holds the next shell out. Where the file is gone, make it by this command
again, ahead of part 1. The `install -d` line was not run as root:
both commands ran in a scratch directory as a user other than root whose
one group owned that directory, the first without `-o` and `-g`, the
second twice with the lock held between its runs. Over the file they
made, an `install` that was handed the descriptor ended at exit 0, and so
did one over a lock file of mode 0200. An `install` that was not handed
the descriptor opens the file for reading: over a file it cannot read it
ends at exit 2 with
`the lock file <path>: the reopen of the checked file through /proc/thread-self/fd: Permission denied (os error 13); nothing was put in place`,
and over one it can read, while the shell holds the lock, at exit 6.

The zone's first directory file then goes in place by
[its own rule](../runbooks/failover/README.md#the-zones-first-file), whose
parts start the installed executable.

For the first
reconciler that the zone has had, create the state directory and run `init`
once as the service's user; an upgrade or a rollback of the executable runs
no `init`, and neither does a host that takes the zone over from another
host. The directory comes first:

```sh
install -d -o kestrike-reconciler -g kestrike-reconciler -m 0700 /var/lib/kestrike-reconciler
```

Then, ahead of `init`, read the mount that holds the new
directory: `init` writes the first `watermark` there.
`findmnt -n -o SOURCE,FSTYPE,OPTIONS -T /var/lib/kestrike-reconciler`
prints one line of three words, as on a host whose `/var/lib` stands on
xfs
`/dev/nvme0n1p1 xfs    rw,noatime,seclabel,attr2,inode64,logbufs=8,logbsize=32k,sunit=1024,swidth=1024,noquota`.
`findmnt` pads its columns with blanks, so read the line by its words and
hold it to no count of blanks: the second word is `xfs` or `ext4`, and
the third holds `rw` among its options, which commas part. For ext4 the
options are held to the rule of [State directory](#state-directory) as
well; the command was run on an xfs mount and on no ext4 mount. Ahead of
the directory's creation it prints nothing and exits 1. Then
`lsblk -s -o NAME,TYPE,PHY-SEC,LOG-SEC <the first word>` lists that device
and each device below it, the layers between the mount and the media. For
each layer, write into the host's change record the statement that
[State directory](#state-directory) asks for: the document of the device
or of its provider, and its words on two points, that a power loss leaves
a 512-byte sector written whole or not at all, and that a flush which
returned holds what it wrote. Where no statement stands for a layer,
write that, and the premise as unverified.

Then run `init`:

```sh
sudo -u kestrike-reconciler /usr/local/bin/kestrike-reconciler init --config /etc/kestrike-reconciler/config.json
```

The `init` line names the executable by its whole path, the file the
unit's `ExecStart=` names, so the command runs the installed file
whatever `PATH` the `sudo` policy gives it.

Two things outside the host stand ahead of the enable: the store table,
made as the row of `table` under
[Configuration file](#configuration-file) states it, and the instance
role with the five actions that this section lists below. Without the
table, or under a role that lacks `dynamodb:DescribeTable`, each start
exits 1 and the service manager starts the unit again 75 s later.

Last, make the service manager read the unit file and enable the unit,
which also starts it:

```sh
systemctl daemon-reload
systemctl enable --now kestrike-reconciler
```

`enable` links the unit under `multi-user.target`, as the `[Install]`
section of the unit file states, so the service starts at each boot, and
`--now` starts it at once. Run neither command on a host whose unit a hold
of
[step R1 of RB-store-degraded](../runbooks/failover/RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore)
holds, a restore's or a takeover's: read
the unit's holds first, under the unit's lock kept through both commands,
as that step states. A restore's hold waits for the `end` line of its own
run, and a takeover's hold has no end. A boot starts an
enabled unit also where a runbook step stopped it, so that step disables
the unit it holds. What the service manager keeps of a stopped unit's last
run is stated under [Exit codes](#exit-codes): enablement at a later read
shows nothing of it, since a unit that was enabled behind its stop reads
`enabled` with no exit status, no start time and an empty `InvocationID`,
and a `disable` behind a stop drops all three. The read that shows it is
`systemctl show -p ExecMainStatus -p ExecMainStartTimestamp -p InvocationID kestrike-reconciler`,
whose empty `InvocationID` says that nothing was kept. The runbooks read
those values of a stopped unit, so enable the unit on each host that runs
it and that no such hold holds.

Read a first deployment's start as
[step 3 of RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service)
reads a start: the unit `active` under one `InvocationID`, that run's
`status_schema=` line and its first status line. The journal of a zone's
first run also holds
`directory file <path>: admitted version <n> as this run's first directory, compared with no earlier directory`,
and its `status.json` reads `directory_read` as `admitted` with that
version: the first admission, which
[the first file's rule](../runbooks/failover/README.md#the-zones-first-file)
leaves to the step that starts the unit.

Wait two tick periods for that first status line, 20 s at the default
`tick_us`, which is that step's Timeout. A first tick that takes longer
is no failed start while the unit reads `active`:
[A tick that runs over](#a-tick-that-runs-over) gives its time, from the
two listings and the count of its store calls.

A takeover makes one last read ahead of those two commands, and enables
nothing where a part of it does not read as stated. Its run takes the
former host's unit lock again and keeps it through the new host's enable
and start, beside the new host's own lock. Under those locks:

1. The former host's holds, by step R1's read behind `whole`: this run's
   `hold` line stands with its `held` line, and no hold of another run
   stands.
2. The former unit: `systemctl is-enabled kestrike-reconciler` prints
   `disabled`, and `systemctl is-active kestrike-reconciler` prints
   `inactive` or `failed`.
3. The new host's holds, by the same read: no hold stands.
4. The watermark, the copy written out first. `new` and `former` are the
   two state directories, each the `state` of the configuration file that
   its host's unit names in `--config`, as `jq -r .state -- <that file>`
   prints it, and each set as one shell-quoted word. On the new host
   `sync -- "$new/watermark" && sync -- "$new" && sha256sum -- "$new/watermark"`
   exits 0 and prints the digest that
   `sha256sum -- "$former/watermark"` prints on the
   former host. The digest reads the bytes alone, so the two `stat` reads
   of the copy's paragraph above are made once more here and print the
   same two lines: the owner, the mode, the link count and the type that
   the start holds the file and its directory to.
5. The new host's census, its six rows made once more in their order: it
   passes as stated above for that host, with the unit
   `kestrike-reconciler` that this takeover installed the one service of
   the zone that row 5 shows there.

A restore's hold in part 1 or part 3 is waited out with both locks
released (`exec 8<&-` in each host's shell), since the restore's run
takes the lock of each file to write the `end` line that the wait is for.
Behind that line the takeover takes both locks again and makes the last
read again from part 1. Every other part that
does not read so stops the takeover, which escalates as stated above for
one that was cut. Beside part 4, where the former host holds a
`status.sealed`, `sha256sum -- "$new/status.sealed"` on the new host prints
the digest that `sha256sum -- "$former/status.sealed"` prints on the former
one, and `LC_ALL=C stat -c '%U %G %a' -- "$new/status.sealed"` prints
`kestrike-reconciler kestrike-reconciler 600`. A
reading of that file that differs stops no takeover: make the copy again
first. Behind the five parts, read under two locks that it has
kept since part 1, the run makes the two commands on
the new host and then releases both locks.

An upgrade, or a way back, on a host whose unit runs goes in this order.
Keep the file that runs at a path that no unit starts, under the digest of
the status reader entry's running-file record: the install removes its
name, and the process holds the file only until it ends. Copy it from
`/proc/PID/exe`, with the unit's `MainPID` for `PID`, since behind an
install that no restart followed the installed name holds another file;
go on only where `sha256sum` of the copy prints that digest, and keep a
copy of the installed unit file,
`/etc/systemd/system/kestrike-reconciler.service`, beside it. That
record's digest and invocation are those of the `running` line that
`kestrike-reconciler running-file` prints ([Commands](#commands)). Run the
word as the service's user or as root: the kernel checks the read of the
process's link, and a read that it refuses reads
`unread` with the system's error. On a host whose installed build answers the word with
`unknown command`, run it from a newer executable staged at a path that
no unit starts: the word reads the unit's process and the files it is
given, whichever file answers it. Name each kept copy with `--kept`, so
that its line stands beside the `running` line. Ahead of the
install of a new executable, read where each input stands. A build that
holds the rule of [State directory](#state-directory) refuses at its
start, with exit 2, an input that an earlier build ran with in the state
directory, and the unit does not start again behind exit 2. `verdict`
opens no state directory, so the read is of the three paths, in a shell
of the service's user or of root:

```sh
config=/etc/kestrike-reconciler/config.json
state=$(realpath -e -- "$(jq -r .state -- "$config")") &&
  for path in "$config" "$(jq -r .directory -- "$config")" "$(jq -r .status_key -- "$config")"; do
    for form in "$path" "$(realpath -e -- "$path")"; do
      case "$form" in "$state"/*) echo "inside $path" ;; /*) echo "outside $path" ;; *) echo "unread $path" ;; esac
    done
  done
```

It prints two lines for each input, one for the path as it is written
and one for the path that `realpath` resolves it to, each held as text
against the resolved path of `state`. Go on only where six lines read
`outside`. An `inside` line names an input that the new build's start
refuses: install nothing, and take that input to the escalation owner of
step 3 of `docs/runbooks/failover/RB-control-plane.md` with the line. An
`unread` line, and a run that prints fewer than six lines, is a read
that failed and shows no place. Six `outside` lines do not show that the
start passes: `init` and `run` compare by device and inode number every
directory that the walk of a path passes, and the read walks no path. It
reads `outside` for inputs that a start refuses, these among them: an
input below a bind mount of the state directory or at a bind mount of a
file the service writes there, a link outside the state directory whose
target passes that directory by `..` or by a link in it, a file outside
it that has a second name at a name the service writes there, and a link
in it where the path that the configuration writes passes a link on its
way to that directory. Run the new executable's `verdict` as well, from
the path it is staged at, which no unit starts, as the paragraph on the
unit's restarts below states: every exit of it but 0 and 5 holds the
install too. `verdict`
reads the file that `--config` names by its absolute path, so it reads a
file that no unit names as it reads the installed one. Where the two builds
read one format of the configuration file, that run takes the installed
file and the order goes on here. Where they read different formats, the
file changes with the executable, and the next paragraph states the order
from this run to the start. Place the
new file with
`install -m 0755 <the new file> /usr/local/bin/kestrike-reconciler`,
which replaces the name; `cp` over the name of a file that runs fails
with `Text file busy`. Bring the new build's unit file where it differs,
with the site's own settings carried over, and reload the service manager
(`systemctl daemon-reload`). Ahead of the restart make the two
reads of the last `status.json` that
`docs/runbooks/failover/RB-control-plane.md` gives for a planned restart
under "What the code does": `part.owners_ended` beside
`part.flags.store`, and `directory_read`. Restart the unit
(`systemctl restart kestrike-reconciler`), since without a restart the
former file runs until its next exit. Read the new run as step 3 of
`docs/runbooks/failover/RB-control-plane.md` reads a start. Where the new
run prints its `status_schema=` line, take its running-file record, also
where a record of the status reader entry covers the file: that step
holds the file of a later start against the zone's latest running-file
record. Where that first run ends by exit 2 or 4 with a line that no run
of the former file printed, the escalation owner that step names rules
whether the kept file goes back, since the new line can name a true
hazard; the kept file goes back only where `sha256sum` of it, read again
at that time, prints the digest of its running-file record, which covers
it under the status reader entry. It goes back by the same acts and in the
order that the status reader entry states, also where the unit is stopped:
under the unit's lock, `install -m 0755` writes the kept copy under the
staged name, and the second name of the replaced file, the rename and the
reads at the path follow. The kept unit file, the reload, the restart and
the running-file record of the run behind it come next. Behind a
new run that ended ahead of its `status_schema=` line, the entry's
put-back takes the place of that order. Each second block below is the one
other order: it installs over a unit that it stopped under the same lock.
The unit file that goes back holds `LimitCORE=1` in its
`[Service]` section, whichever build it starts: a kept unit file that
lacks the line, as that of a build that sets no core limit for itself,
takes the line ahead of its `install`, here and in the second block of
the way back below, since without it the run stands under the service
manager's default limit. Behind the reload,
`systemctl show -p LimitCORE -p LimitCORESoft kestrike-reconciler` prints
`LimitCORE=1` and `LimitCORESoft=1`; restart or start the unit only where
it does. A kept unit file of a build earlier than the unit's `Type=exec`
holds `Type=simple`, and the type goes back with it.
Where the two builds read different formats of the
configuration file, the former build's file goes back with the kept
executable, in the order of the next paragraph: the kept executable alone
ends its start at exit 2 on the new build's file. On a stopped unit that
restart is a start of that step,
behind its read of the hold of step R1 of
`docs/runbooks/failover/RB-store-degraded.md`. An `inside` line of the
read does not hold the return of a file that started with that input
where it stands.

The configuration file changes with the executable where the two builds
read different formats of it. `--version` prints the format a build reads
on its line `family=configuration` and reads no file, so run it from the
kept copy of the file that runs and from the new file where it is staged:

```sh
<the kept copy> --version | grep '^family=configuration '
<the new file> --version | grep '^family=configuration '
```

The line reads `family=configuration reads=1-1` from a build that reads
format 1 and `family=configuration reads=2-2` from a build that reads
format 2. Where the two lines are equal, the file stays as it is and the
order above is whole. Where they differ, neither build starts on the
other's file: the start ends at exit 2 on the line that
[Configuration file](#configuration-file) gives for a file of another
format, and the unit does not start
again behind exit 2. The order is then the one below, in which each
build's file is kept and the unit is stopped while the two files change
places:

1. Keep a copy of the configuration file as the running build reads it,
   beside the kept executable, in a directory that is no parent directory
   of the file's path.
2. Write the new build's file beside the old one, under a name of its own
   that no unit names, with the owner and the mode of the old one. From
   format 1 to format 2 it is the old file with `"format": 2` and with no
   `replacement`, the two fields that
   [Configuration file](#configuration-file) names. Ahead of it, read each
   shard's `layout` in the directory file against the `replacement` of the
   old file: the new build replaces a lost volume in the `layout` of its
   shard, so a shard whose `layout` differs from that `replacement` takes
   a replacement of another layout than the former build gave it.
3. Run the staged executable's `verdict` on the new file at that name, as
   the service's user. Go on only where it exits 0 or 5: the build then
   loaded the file, and 5 is a volume listing that came back incomplete.
   Every other exit holds the install: 2 is the loader's refusal, 126 the
   CPU check's, and 1 a boot clock that failed to read or a `sudo` that
   started no run.
4. Leave the file at the unit's path as the running build reads it until
   the unit is stopped. The unit starts the former executable again 75 s
   behind each exit other than 2, 3, 4 and 126, and such a start over the
   new file ends at exit 2, behind which the unit starts no more.
5. Take the unit's lock and read its holds, by the rule of
   [step R1 of RB-store-degraded](../runbooks/failover/RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore).
   Under that lock, stop the unit, rename the new file over the unit's
   path, install the executable, bring the unit file and reload the
   service manager as above, and start the unit. Where a hold stands or
   the lock is not taken, stop nothing and rename nothing.

The commands stand in two blocks. In each, a line runs only behind the
success of the line ahead of it, so a block ends at the first command that
fails and makes no change behind it. The first block makes points 1 to 3
and changes no file that a unit names. Its first test goes on only over a
file of format 1, so that an entry behind the rename writes nothing over
the kept copy:

```sh
config=/etc/kestrike-reconciler/config.json
[ "$(jq -r .format -- "$config")" = 1 ] &&
  cp -p -- "$config" <the kept copy of the configuration file> &&
  cp -p -- "$config" "$config.new" &&
  jq 'del(.replacement) | .format = 2' -- "$config" > "$config.new" &&
  { sudo -u kestrike-reconciler <the new file> verdict --config "$config.new"; echo "verdict $?"; }
```

Go on only behind a line `verdict 0` or `verdict 5`. Where a loop runs,
enter the second block only where its last document reads
`complete.store` true, behind `verdict 0` as behind `verdict 5`:
`verdict` opens no table, and a new run exits 1 at the table's open while
the store does not answer, where the loop that runs goes on. Where no loop
runs, this condition holds nothing back. A run that
prints no `verdict` line ended at an earlier command, whose own line says
why; the first test prints none.

The second block makes point 5, in one shell of root. It opens with the
lock line of step R1 and that step's read of the holds, and asks whether
a hold stands. Answer `yes` only behind `locked` and `whole` and only
where no hold stands by that step's rule; every other answer ends the
block with nothing stopped:

```sh
config=/etc/kestrike-reconciler/config.json
hold=<the unit's hold file>
exec 8<"$hold" && flock --nonblock 8 && [ /dev/fd/8 -ef "$hold" ] && echo locked &&
  cat /dev/fd/8 && [ "$(tail -c 1 /dev/fd/8 | wc -l)" -eq 1 ] && echo whole &&
  read -r -p 'no hold stands? ' reply && [ "$reply" = yes ] &&
  cmp -- "$config" <the kept copy of the configuration file> &&
  sync -- "$config.new" &&
  systemctl stop kestrike-reconciler &&
  mv -T -- "$config.new" "$config" &&
  install -m 0755 <the new file> /usr/local/bin/kestrike-reconciler &&
  sync -- /usr/local/bin/kestrike-reconciler &&
  install -m 0644 <the new build's unit file> /etc/systemd/system/kestrike-reconciler.service &&
  systemctl daemon-reload &&
  sleep 3 && changed=$(stat -c '%Z' -- "$config") && [ "$(date -u +%s)" -ge "$((changed + 2))" ] &&
  systemctl start kestrike-reconciler && echo started
```

`cmp` ends the block, with a line that says where the two differ, where
the file at the unit's path is no longer the
one that the first block kept, as behind an edit of RB-census step 3
between the two blocks: enter the first block again. The first `sync`
writes the new file out ahead of its rename, and the second the executable
ahead of the start. The unit file's line places the new
build's unit file with the site's own settings carried over, also where it
equals the installed one. `sleep 3` keeps the rename two whole seconds
below the new run's start, which the comparison of
[step 2 of RB-control-plane](../runbooks/failover/RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage)
asks of a change that it counts as ahead of the start. The test behind it
ends the block with the unit stopped where the clock does not read so, as
behind a step of the wall clock: start nothing, and take the unit to the
escalation owner of step 3 of that runbook. The block prints `started`
behind its last line alone. A block that prints no `started` ended early,
at a command whose own line says why or at a test, which prints none: read
`systemctl is-active kestrike-reconciler` and the format of the file at
the unit's path, and a unit that stands stopped on the renamed file with
the unit file in place, behind a block whose last line printed nothing,
ended at the clock's test. A block that ended at the start itself printed
the service manager's line of a failed job, since the unit is `Type=exec`
(the paragraph on its restarts below): start nothing further, record
that line and escalate as the start rule of step 3 of that runbook states
for a start command that exits above 0. Behind the start the order
above goes on, from the read of the new run. The shell holds the lock
until `exec 8<&-` or its end, also behind a block that ended early. Behind
the start, or behind an ended block once the unit stands as this order
leaves it, release the lock: `exec 8<&-`.

Behind a cut, a block that ended ahead of its last line or a shell that
was lost, read where the order stands ahead of any further command:
`jq -r .format -- "$config"` prints the format of the file at the unit's
path. Where it prints 1, nothing was renamed and the former pair stands:
behind the second block's lines up to the answer, start a unit that the
block stopped, and take the order again from its first block. Where it prints 2, the rename was
made: enter neither block from its top, and go on from the first `install`
line of the second block, in the shell that holds the lock or, in a new
shell of root, behind that block's lines up to the answer. From a file of
format 2 under the former executable the way back below leads back as
well.

Ahead of a way back, hold the `reads=` ranges of the former build's
lines `family=ShardRecord`, `family=VolumeRecord`, `family=Census` and
`family=Receipt` to those of the build that ran. Where a range of the
former build ends below the later one's, read the `format:` line of
each record of that family with `kestrike-record`: one above the former
range stays in the table, and the way back waits for it. Over such a
shard record the former build ends at exit 3 at every start
([RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service),
step 3), over a volume record or a receipt it leaves the shard unread,
and over the census every shard of the zone.

The way back puts both files back, in two blocks of the same form. The
first keeps the file that it replaces, the new build's, under a name of
its own beside the kept executable, and writes the former build's file
beside the unit's path as `config.json.kept`: the file at the unit's path
with `"format": 1` and with the `replacement` of the kept copy, so that a
change made since the upgrade, as a `population_cap` that RB-census step 3
raised, goes back with it. It prints the names of the fields in which
that file differs from the kept copy, `[]` where none does, and runs the
kept executable's `verdict` on it. Its first test goes on only over a file
of format 2, so that an entry behind the rename writes nothing over the
copy it keeps:

```sh
config=/etc/kestrike-reconciler/config.json
kept=<the kept copy of the configuration file>
[ "$(jq -r .format -- "$config")" = 2 ] &&
  cp -p -- "$config" <the kept copy of the new build's configuration file> &&
  cp -p -- "$config" "$config.kept" &&
  jq --slurpfile former "$kept" '.format = 1 | .replacement = $former[0].replacement' -- "$config" > "$config.kept" &&
  jq -n -c --slurpfile a "$kept" --slurpfile b "$config.kept" '$a[0] as $a | $b[0] as $b | [$a + $b | keys[] | select($a[.] != $b[.])]' &&
  { sudo -u kestrike-reconciler <the kept copy> verdict --config "$config.kept"; echo "verdict $?"; }
```

Read each printed name against the record of its change. Where the former
build is to run with another value of a field, write that value into
`config.json.kept` and enter the block's last line again. Go on only
behind `verdict 0` or `verdict 5`, under the upgrade's condition on a loop
that runs. A new build that ends at each start or stays stopped leaves no
loop and no document, and the way back holds without one. Three reads then
stand in the document's place: the kept executable's `verdict` on
`config.json.kept`, which shows that the former build loads its file; the
reply of the `describe-table` read of
[step 1 of RB-store-degraded](../runbooks/failover/RB-store-degraded.md#step-1-confirm-the-outage),
which shows the table's identity (`Table.TableId`) and, from the
operator's own host, that the store answers the `DescribeTable` a start
opens the table with; and the read of the holds that the second
block opens with. The escalation owner of
[step 3 of RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service),
who rules whether the kept file goes back, approves the second block on
those three, also where the table's read fails: while the store does not
answer, the former build ends at exit 1 at the table's open and starts
again by itself every 75 s. Record in the deployment's record
that a way back begins, ahead of the second block, and its end behind the
read of the new run. The second block is the upgrade's with
the kept files in the new ones' places, under the same lock and behind
the same answer:

```sh
config=/etc/kestrike-reconciler/config.json
hold=<the unit's hold file>
exec 8<"$hold" && flock --nonblock 8 && [ /dev/fd/8 -ef "$hold" ] && echo locked &&
  cat /dev/fd/8 && [ "$(tail -c 1 /dev/fd/8 | wc -l)" -eq 1 ] && echo whole &&
  read -r -p 'no hold stands? ' reply && [ "$reply" = yes ] &&
  cmp -- "$config" <the kept copy of the new build's configuration file> &&
  sync -- "$config.kept" &&
  systemctl stop kestrike-reconciler &&
  mv -T -- "$config.kept" "$config" &&
  install -m 0755 <the kept copy> /usr/local/bin/kestrike-reconciler &&
  sync -- /usr/local/bin/kestrike-reconciler &&
  install -m 0644 <the kept unit file> /etc/systemd/system/kestrike-reconciler.service &&
  systemctl daemon-reload &&
  sleep 3 && changed=$(stat -c '%Z' -- "$config") && [ "$(date -u +%s)" -ge "$((changed + 2))" ] &&
  systemctl start kestrike-reconciler && echo started
```

A cut of the way back leads back. Where `jq -r .format -- "$config"`
prints 2, nothing was renamed and the new pair stands: behind this block's
lines up to the answer, start a unit that the block stopped. Where it prints 1,
go on from the first `install` line of this block, as stated above for
the upgrade. Take neither the upgrade's blocks nor a kept copy of the new
build's file there: each puts the zone back on the build that is being
taken back.

The directory file takes another order, since a running loop rereads it
at each tick: the build that reads a new format of it runs on every loop
of the zone ahead of the first edit that writes that format, and on a way
back the file goes back first
([The zone's local disks](#the-zones-local-disks)). `--version` prints its
formats on the line `family=directory`: where the range of each of the two
builds holds the `format` of the directory file as it stands, that file
stays through the upgrade and the way back.

The unit mounts the file system read-only for the service
(`ProtectSystem=strict`) and opens `/var/lib/kestrike-reconciler` for
writes with `ReadWritePaths=`, which leaves the directory's owner and mode
as they are on disk. `run` checks both at each start and exits 4 for a
directory that is absent, belongs to another user, or grants its group or
others a permission. `RequiresMountsFor=` orders the unit after the mounts
that path needs. To keep `state` elsewhere, change both settings to the new
path.

The unit gives the service a temporary directory of its own at `/tmp` and
at `/var/tmp` (`PrivateTmp=yes`) and shows it `/home`, `/root` and
`/run/user` empty (`ProtectHome=yes`). A path under one of those five
names another file to the service than to a shell on the host, or no file,
so keep the configuration file, the directory file and the status key file
outside them: `run.directory` of `status.json` then names to an operator
the file that the service rereads.

The unit restarts the service after every exit except 2, 3, 4 and 126,
which need an operator: a configuration or state directory to repair, a
withdrawn store client to diagnose, or an executable built for another CPU
than the host's, which needs another host or another build. A restart follows the run's end by 75 s
(`RestartSec=75`), above the 60 s window of `status-absent`
([Status output](#status-output)). The unit is `Type=exec`: the service
manager counts a start as made once the process's `execve` of the program
has succeeded, and reads the unit `activating` until then
(`systemd.service(5)`). So `running-file` names the program for a unit that
reads `active` ([Commands](#commands)), and `systemctl start`,
`systemctl restart` and `enable --now` exit above 0, with the service
manager's line of a failed job, where it did not count the start as made:
the file at the unit's path could not be executed, or the program ended
with a failing status before the service manager had read its `execve`.
The restart rule holds behind such a start as behind every other exit.
Ahead of the first restart of the unit
on a new executable, run that executable's `verdict` over the
configuration file that its start reads, the installed one or, in an
upgrade that changes the file, the new one at its own name, as the
service's user, its standard error captured as
[Commands](#commands) states: exit 2 is the loader's refusal, as
of a `tick_us` below one millisecond (`TickFloor`), which would stop the
unit at that restart, so correct the value first; exit 126 with the CPU
check's line ([Exit codes](#exit-codes)) says that the executable is built
for another CPU than this host's, and the unit would stop on it as well;
`verdict` makes one
provider read, and it compares no input with the state directory. A
`verdict` that loads does not show that `run` will load. `verdict` opens
the configuration file, the directory file and the status key file through
the kernel's own resolution of each path, which follows a symbolic link of
procfs. `run` walks each of the three paths and refuses one that passes
such a link, also where the link stands in a middle component or in another
link's target, and its walk fails where it must hold more directories open
than the process may hold descriptors ([State directory](#state-directory)).
A `verdict` run by hand also resolves the paths in its shell's view of the
mounts, which can differ from the unit's. So before you take the working
unit down, check each of the three installed paths for a link of procfs, a
component at a time and through each link's target, as `namei -- <path>`
prints them, and correct a path that passes one first. A stop waits for the tick in progress,
up to `TimeoutStopSec` ([Tick timing](#tick-timing)).

The unit sets `LimitCORE=1`. A dump of the run holds the report key and
the planned-request key of every host the directory lists, the key that
seals its status and the instance role's credentials, as the run's memory
holds them. The value is 1 byte, soft and hard, since zero bounds a core
file alone: where the host's core pattern pipes to a collector, the kernel
ignores a limit of zero (core(5)), starts the collector at each death by a
signal whose act is a dump and hands it the run's memory, of which the
collector keeps what its own rule says, while under 1 byte the kernel
aborts the dump ahead of the collector's start. Under zero
`systemd-coredump` of systemd 252 keeps no core file and records the run's
environment, command line and mappings in the journal. The unit gives that
environment no key and no credential: the unit file names no
`Environment=` and no `EnvironmentFile=`, the service's sources read one
variable, `INVOCATION_ID`, which the journal holds for each line of the
run, the keys reach the run through its input files and the credentials
over the network ([Credential read](#credential-read)). On one aarch64
host (kernel 6.12, systemd 252, the core pattern piped to
`systemd-coredump`), a unit's process that `SIGQUIT`, `SIGABRT` or
`SIGSEGV` ended under `LimitCORE=1` left no entry of the collector in 9
deaths of 9, and the journal's line of its end read `code=killed`; under
`LimitCORE=0` each of 9 left an entry with no core file, and the line read
`code=dumped`. The process was a `sleep` under a user's service manager,
and a host of another kernel or collector is read on that host. The
program sets the same limit for itself in `main`, behind its disposition
of `SIGXFSZ` and ahead of its read of the command line, so `init`,
`verdict`, `check`, `install` and `marks` run by
hand hold it whatever limit their shell holds, and so does a `run` under a
unit whose limit a drop-in raised. A shell's own word sets another value:
`ulimit -c 1` of Bash 5.2 sets 1,024 bytes, and 512 in its POSIX mode,
where `prlimit --core=1:1` sets 1 byte (one run each on that host). Where
the hard limit is zero and the process may not raise it, as under a
drop-in's `LimitCORE=0`, the limit stays zero, under which the kernel
writes no core file and still starts a collector. A `run` then writes
one line on standard error ahead of its read of the configuration,
`kestrike-reconciler: core limit: the hard limit of 0 bytes stays, since this process may not raise it: where the core pattern pipes to a collector, the kernel still hands it this process's memory`,
and goes on, and each other command goes on with no line of it. A dump for a diagnosis
therefore takes a privileged change of the running process's limit
(prlimit(2)), which no run here made, on an
isolated host whose directory file, status key and credentials are
disposable and are thrown away afterward. A dump that a host holds of this
service stays on that host and is sent to nobody.

The unit sets no `LimitNOFILE=`, `TasksMax=` or `MemoryMax=`. A site that
adds one keeps it above what a run takes:

- Descriptors. A store call of the survey sends sixteen reads at once, each on
  a connection of its own, and the client keeps those connections. A run that
  keeps them beside one idle connection for each of its two other clients
  holds twenty-five between ticks: its three standard streams, three on the
  state directory, `watermark` and the eighteen connections. Each tick's
  reread of the directory file opens two more for the read, a status publish
  opens one more, one staged file at a time, each credential
  refresh in flight one more, and a name
  lookup in flight holds one socket for each name server of the resolver
  file that it has asked, until it returns; the C library reads three
  name servers at the most from that file. A client runs up to four
  lookups at a time, so by that count the lookups of the three clients
  hold up to 36. A whole replace of
  `watermark`, which a raise makes where it brings two or more new marks or
  finds no free slot, opens its staging file and its directory on top of
  those. A start takes more than a tick: until the state directory's check
  has compared them, it holds one descriptor for each of its three input
  files and one for each directory of each file's path, the root among them,
  so the files in the layout of [Directory file](#directory-file) take
  thirteen beside the three streams, and the load passes from a limit of
  17. Behind the lock the check opens the state directory and walks each
  input's path once more while the load's thirteen are held, so the least
  limit that starts is 23, and `4k + 11` with `k` directories in the
  configuration file's path. A limit of 16 or less ends the start at exit 2
  in the load, with `Too many open files (os error 24)` on the line of the
  file it could not open; 17 and 18 end it at exit 4, on the state
  directory's line; 19 to 22 end it at exit 2 with the same words behind
  `configuration file` or the directory file, the check's walk. With the
  three files in one directory the load passes from 16, and the least limit
  that starts is 21, `4k + 9`. The unit leaves both exits to an operator.
  These are counts of the
  runs measured and of the code, and no bound of a run. The
  operation that meets a limit names the exit. An open of the state
  directory's files at a start ends the run at exit 4 with
  `Too many open files (os error 24)` on the state directory's line, and
  so does a status publish on a tick after which the store client reads
  admitted; a publish that meets the limit on the withdrawing tick is
  named on standard error and the run exits 3. The unit leaves both exits
  to an operator. A reread of the directory file that meets the limit
  ends no run: the tick names the file with
  `Too many open files (os error 24)` on standard error, and so does each
  later tick under that limit. Its status line reads `shards=0` where the
  run has admitted no directory, and each shard of the directory it last
  admitted reads `Unobserved` where it has. A tick needs more than a start
  does, by the connections of its store calls. Name servers that stop
  answering raise a run further, since each lookup then holds its sockets
  until the C library gives up. The runs measured below are of a build whose
  store call sent one read, so each count of a tick takes up to fifteen
  connections more. The shipped binary with its three clients, run on
  one aarch64 host against local stand-ins and a resolver file of three
  name servers that answered nothing, held 37 descriptors at the highest
  of its samples. Under each limit tried from 23 to 36 a status publish
  met the limit and the run ended at exit 4, 46 to 114 s into the silence.
  Under each limit tried from 37 to 128, and under none, it went on and
  named its failed reads; where a name server answered again, tried under
  no limit and under 40, it read whole again from the third tick. With
  two name servers in the resolver file it held 26. So a site keeps
  `LimitNOFILE=` at 128 or above, a round figure above the count: the
  twenty-five between ticks, the reread's two, the publish's one, two
  refreshes for each client and the 36 sockets of twelve lookups make 70, and
  each
  lookup opens the resolver's files for a moment beside them. The child
  process of the crate's
  service cases (`runs::child` in
  `crates/kestrike-reconciler/tests/service.rs`), which runs the loop over
  fakes that hold no connection and reads three inputs whose paths each
  pass five directories, the root among them, held seven descriptors at a
  tick, the count between ticks less its connections, and its start took 29:
  under a limit of 21
  or less the load failed on the first input it could not open, which the
  binary reports with exit 2, under 22
  and 23 the state directory's open exited 4, under 24 to 28 the
  comparison behind the lock exited 2 on the configuration file, and under
  29 the child ran whole. A start passes from a limit of 23, and a tick meets
  a limit below its own count: a read whose connection does not open is lost,
  and a publish and a reread end as stated above. The same exits stand for a
  run that gains descriptors behind its start, as by refreshes and lookups in
  flight, or whose limit is lowered while it runs. The
  shipped binary with its three clients, against local stand-ins on one
  aarch64 host, ended by the bands above under each limit tried below 23
  and started under 23, and under 21 with its three files in one
  directory. A
  whole replace that meets the limit fails its
  raise: the store client withdraws under `Log` and the run exits 3 behind
  a line `the watermark did not record: <error>` whose error ends with
  `Too many open files (os error 24)`, so
  read the unit's descriptor limit ahead of a repair of the disk behind a
  `Log` withdrawal.
- Tasks. A run starts the loop's thread and, for each of its three
  clients, one credential refresh thread and one name lookup thread: seven
  threads. A client runs one refresh at a time, and starts a second refresh
  thread only where a refresh begins before the thread of the one ahead of
  it has returned. It starts up to four lookup threads while lookups are in
  flight, so those threads are nineteen at the most. A store call of the
  survey starts one thread more for each of its reads behind the first, up to
  fifteen, and they end with the call. So a run holds twenty-two threads while
  such a call is out beside the seven, and thirty-four at the most. A site
  keeps `TasksMax=` at 64 or above, a round figure above the thirty-four.
  Under a bound of 1 each start exits 1 with
  `stage: Credentials, kind: WouldBlock`, and under a bound of 2 with
  `stage: Connect, step: lookup, kind: WouldBlock`; the unit starts it again each time.
  Under a bound of 3 to 21 the run goes on short. A listing whose client has
  no helper thread stays out of `complete=`. A read of the survey whose thread
  does not start is lost. A tick sends sixteen lost reads a second time, and
  each one behind those leaves its shard `Unobserved`, so under a bound of 20
  a zone of more than some 48 shards reads two shards of each group so on
  every tick. The runs measured printed no
  line for it: their build preceded the tick's line for a failed read
  ([Failed reads](#failed-reads)), which names such a listing's first
  failure on standard error.
- Memory. The resident size grows with the directory's shards and with
  every volume and instance the zone's listings return, those of other
  workloads included. A release build on one aarch64 host, run against
  local stand-ins of the store table and of EC2 over TLS for 300 s,
  held 12 MiB at 2 shards, 21.5 MiB at 200 shards, 27.5 MiB at 1,000
  shards and 44.5 MiB at 4,000 shards. From 2 shards to 200 the sixteen
  connections of a store call and its threads take most of the growth;
  above 200 shards each shard takes 6 to 8 kB. Those are the sizes most
  samples of a run read. Its highest size stands above them: 28.5 MiB at
  1,000 shards and 58 MiB at 4,000 shards. A build whose store call sent
  one read held 28 MiB at 100 shards, 32 MiB at the highest, in a zone
  whose listings returned 50,000 other volumes and 20,000 other instances
  in pages of 100; about 16 MiB of it went to those listings. That zone
  was not run again with sixteen reads. The size
  follows the zone and holds as the run ages. Eleven runs of today's
  sixteen reads at 200 shards, the longest of 50,714 ticks, each ended
  within 220 kB of the anonymous size of their second tenth. Of the
  build with one read, runs of 180,000 ticks at 2
  shards, of 45,000 ticks at 70 shards, and of 45,000 to 135,000 ticks
  under listings whose 500 other volumes or instances changed every ID
  several times a second, each ended within 130 kB of the size of its
  first tenth, and so did runs of 70 to 90 minutes whose store reads,
  listings, credential reads or name lookups failed or went unanswered
  throughout. These are resident sizes of the process and no size for
  `MemoryMax=`, which limits the whole charge of the unit's cgroup: a site
  that sets it measures that charge on its own unit. A run that the kernel
  ends at `MemoryMax=`
  prints no line of its own; the journal names the kill, and the unit
  starts the run again after `RestartSec`.
- Journal. Both streams of a run go to the journal as one stream, and the
  unit sets no `LogRateLimitIntervalSec=` or `LogRateLimitBurst=`. A tick
  prints its status line. It prints one line more for each source whose
  read failed, one for a tick that ran over, and one for a slow publish.
  No line lists shards or hosts. A release build on one aarch64 host, run
  against local stand-ins at 200 shards and 50 hosts at the default
  `tick_us`, printed 8,640 lines and 1.7 MB a day in a sound zone. The
  largest day of the outages tried had both EC2 listings answer HTTP 500:
  three lines a tick, 25,920 lines and 3.4 MB. Reads that were never
  answered printed five lines a tick over fewer ticks, 3.4 MB as well.
  These are bytes of lines, and an entry of the journal file takes more.
  The journal's defaults are 10,000 messages of a service in 30 s and
  48 kB a line (`journald.conf(5)`). That largest day prints nine lines
  in 30 s, and the longest line, the run's first, is under 900 bytes. By
  that manual page the journal drops every message of a service behind the
  10,000th of an interval, status lines among them, and names the count in
  a line of its own. No journal service ran behind these counts. Runs at 2
  shards with `tick_us` at 1 ms, 3 ms and 10 ms printed 7,390, 5,338 and
  3,577 lines in 30 s, at the 82 ticks a second that the syncs of a
  publish left on that host's disk.

Those figures come from one host and from stand-ins: no run against the
store service or EC2 stands behind them.

The run opens the store table once, by `DescribeTable`, and reads the
table its name names for the life of the run. Keep the configured `table`
bound to one table for that life: stop the service before you delete,
restore or repoint the table, as steps R1 to R3 of
[RB-store-degraded](../runbooks/failover/RB-store-degraded.md#store-restore)
state. Those steps start a unit again in one case alone, step R1's
rollback before a planned restore. Behind an actual restore of the table
each unit they stopped stays stopped: that runbook has no step that
reopens the fleet on the restored table. A restart against a restored
table whose shard records name the old table's namespace withdraws under
`Namespace` and exits 3.

The service reads its AWS credentials from the instance role, through
IMDSv2, and from no other source. Grant the role of a service that plans
these actions and no other:

- `dynamodb:DescribeTable` and `dynamodb:GetItem` on the store table;
- `ec2:DescribeVolumes`, `ec2:DescribeVolumeStatus` and
  `ec2:DescribeInstanceStatus`.

In a build without the lab cfg, and in a lab build whose start plans, the
run sends those five actions only. The acting start of a lab build sends
three more, which
[The role and the user of a start that acts](#the-role-and-the-user-of-a-start-that-acts)
names. The planner's loop calls `ZoneLoop::tick`,
whose survey reads, `ZoneLoop::ended`, which records the loop time of the
tick's end and sends nothing, and `ZoneLoop::deadline`, and its zone
listings send the three describe actions. The reconciler's gated steps take a gate that
no default build of the crate can construct, and the run calls none of its
ungated write steps.
Three checks back this: that call path, the service test's check that its
fake table receives no `PutItem`, and the role's limits, which refuse every
other action at the deployment.

`verdict` signs with the same credential source and sends
`DescribeVolumes` and `DescribeVolumeStatus` alone, so a role that allows
`ec2:DescribeVolumes` and `ec2:DescribeVolumeStatus` runs it. Of the
configuration its module takes the zone's bounds alone, beside the volume
listing, the boot clock and a writer: it builds no store table, and a crate
test holds its text free of the names that reach the state directory, the
store client and the table. A second test holds that the module's run
creates no entry at the configured `state` path and, by the modification
time of the directory that holds its files, makes no entry there that it
removes again; a run that set that time back itself would pass it. The
binary hands the zone's bounds and the volume listing it built to one
function of the crate,
`process::verdict`, which runs the command over the process's boot clock and
standard output and returns its exit code. The crate's tests run that
function over a volume listing of their own, each in a process of its own,
and hold its lines on standard output, its empty standard error, its exit
code and what the directory that holds its files held ahead of the run. No
test runs the binary's own `verdict` over a configuration that loads, since
the listing the binary builds would call EC2: the dispatch of such a
command line to `verdict`, the construction of that listing and its
hand-over are the statements of the binary that no test runs, and a crate
test over the binary's source holds the body of its `verdict` function and
the statements of `main` ahead of its dispatch free of the names by which
the binary opens the state directory and the store table. The branch of
`process::verdict` for a boot clock that fails to read is run by no test
either, since the clock is the process's own.

## The acting start of a lab build

A build under the lab cfg `kestrike_lab`, which no shipped binary is,
compiles one more start of the service: a start whose rounds carry the
survey's plan out. Each such round calls the zone loop's `actuate` once,
behind its survey and with that survey, ahead of the round's seal and
publish, so a step's result reads in the next round's status. A build
without the lab cfg compiles no call of the actuation, no constructor of a
gate and no sender of `AttachVolume`, `DetachVolume` or `PutItem`
(`crates/kestrike-reconciler/src/act/`; the case
`the_service_opens_no_deploy_phase_and_calls_no_actuation` of the crate
holds the one call to the file that the lab cfg guards).

On this tree the program itself acts in no build. Its lab start reads three
of its premises as missing, prints each, and plans:
[The premises of a start](#the-premises-of-a-start) states them. The cases
of `crates/kestrike-reconciler/tests/acts.rs` run the acting start's own
loop with the premises given as values.

### The setting

The service acts only where its configuration file holds the optional
member `lab_acts`. Without the member the service plans, in every build.

| Member of `lab_acts` | Meaning |
| --- | --- |
| `assignment` | The absolute path of the signed assignment of the host the service runs on, the file `assignment` that `kestrike-owner init` writes into the owner's state directory. |
| `host_key` | The absolute path of the host key that assignment verifies under, the file `host.key` of the same directory. The service reads the key once, for that verification, and keeps no copy. |
| `takes_over` | Optional. A host number: the holder of the zone's acting loop that this start takes the zone over from ([One acting loop a zone](#one-acting-loop-a-zone)). |

A build without the lab cfg refuses a file that holds the member, at
`init`, `run`, `verdict` and `check`, behind the file's path, with
`` configuration field "lab_acts": this build carries out no plan and reads the member in no word; a lab build alone takes it, and a service without it plans only ``
and exit code 2. The line prints no value of the member. A lab build
loads the member and reads neither file at the load.

The service reads both files as the user it runs as, and no file's mode
is widened for it: it runs as the user that holds the owner's state
directory on its host. A start that cannot read or verify one of them
prints the cause behind
`` act: the assignment of this service's own host gave no qualification: ``
and plans.

### The premises of a start

A start whose file holds `lab_acts` acts only where four premises hold.
One judgment reads the four and names every missing one, each on a line
`` act: lab_acts is set and this start plans only: <premise> ``. A start
that lacks one plans for its whole run, and its first round ends with
`` tick <n>: act: the round's plan is not carried out: <premise>; at_us=<t> ``,
which names the first premise it lacks: the missing mark, in a build
that writes none.

| Premise | Where the program reads it | On this tree |
| --- | --- | --- |
| The build writes the loss fence's mark. | `writes_fence_mark` of `crates/kestrike/src/failover/zone_loop/actuate.rs`, the kernel crate's own reading of `marks_written`. | Missing in every build. |
| The service has a source of host reports. | The source the program installs. | Missing: the program installs none. |
| The service has a judgment over the words of the zone's hosts. | The judgment the program installs. | Missing: the program installs none. |
| The assignment of the service's own host names the zone that the file's `name` names. | The assignment at `lab_acts.assignment`, verified under the key at `lab_acts.host_key`, whose instance is the machine's own. | Read at each start. |

No member of the file, environment variable or argument states that a
premise holds. The standby gate is made from the qualification of that
assignment and from nothing else.

### What holds a round

A start that acts judges the words of the hosts its directory lists at
its first round and at each round whose directory file is another than
the one judged, ahead of that round's act. A round is carried out whole
or not at all. The first cause that holds a round is printed once, as
`` tick <n>: act: the round's plan is not carried out: <cause>; at_us=<t> ``,
and again where the cause changes. A held round writes no record and
sends the provider nothing. The causes:

- a listed host's word does not hold, or no judgment was made for the
  round's directory;
- the directory lists no host of the instance that the service's
  assignment names;
- the directory lists a disk, or a listed shard has no record that was
  read and states a shared reach: this start acts for shards of shared
  reach alone, and an absent record states none;
- the plan holds a step of a shard that the service's own host owns: a
  loop acts for a shard from another host than its owner's;
- the plan holds a step of a shard whose volume no word names;
- a listed shard holds a receipt that has not ended, one of a later
  generation than the shard's record, at any phase and under a hold or
  not: the line names the shard and the phase, and the start carries
  nothing out beside a replacement;
- the round's write of the zone's record was not acknowledged, or
  another host's loop holds the zone
  ([One acting loop a zone](#one-acting-loop-a-zone)).

Stop the service before you list a disk in a directory file of its zone.
The judgment's answer holds no time: a word holds for a directory file
and not for an age.

### One acting loop a zone

The state directory's lock keeps a second run off one directory. One
record of the store keeps a second host's loop from acting for the zone:
`acting#<zone>`, which holds the zone and the number of the host whose
loop acts (`crates/kestrike/src/failover/acting_loop.rs`). A lab build
alone reads and writes it, and the `--version` answer of a lab build
alone declares it, as `family=acting-loop`. The decoder prints it under
`kestrike-record acting#<zone>`. A build without the lab cfg neither reads nor
writes the record. The record is no family of the declared format set
that `format-set` prints.

- A round's first act stands behind the round's own acknowledged write
  of the record, at the version of the loop's last acknowledged write. A
  write whose reply did not come, a store that refused or did not answer
  and a write that lost its condition each end the round with nothing
  carried out. Behind a reply that did not come the next round reads the
  record first.
- Where the table holds no record the loop creates it. Of two loops that
  start at one instant the table accepts one create, and the other loop
  is turned away.
- A loop that reads its own host's number writes the record back and
  goes on, as the same host's next start does.
- A loop that reads another host's number is turned away ahead of its
  first call at the provider: it names the holder, carries nothing out
  until its next start, and plans. So is a loop whose write lost its
  condition to another loop's write.
- No reading of time takes a zone over. A start takes it over only in
  its first round and only where `takes_over` names the very host the
  record holds. The loop that took over plans no step until the warm-up
  of its start has ended, and records a gone host's next attach entry a
  settle time behind its first survey, as every new loop does
  (`a_new_loop_records_a_gone_hosts_next_entry_a_settle_time_after_its_first_survey`
  in `crates/kestrike/src/failover/zone_loop_tests/reclaim.rs`). A start
  whose first round was held reads the record in a later round and is
  turned away: start it again.

To move a zone's acting loop to another host:

1. Stop the service of the host the record names, and read that its
   unit is inactive. A round of it that began ahead of the takeover can
   still act for as long as one tick and one call last, and nothing in
   the record stops a request that has left.
2. Set `takes_over` in the other host's file to the number that
   `kestrike-record acting#<zone>` prints as `holder`.
3. Start that host's service. Its first round prints
   `` act: this loop of host <n> took the zone over from host <m> by the configuration's word, in the first round of its start, and carries its first step out behind that start's warm-up ``.
4. Take `takes_over` out of the file again: a later start over its own
   record needs no word, and a word that names another host than the
   record's holder takes nothing over.

The record does not replace the person's check that one reconciler runs
for each zone
([step 2 of RB-activation](../runbooks/failover/RB-activation.md) and
[step 3 of RB-control-plane](../runbooks/failover/RB-control-plane.md)):
the start line of a service that acts says so.

### The lines of a run

Each line stands on standard error behind `kestrike-reconciler: `. A
line with `at_us=` carries the loop's clock in microseconds, or
`at_us=unread` where the clock did not read. A line is printed where it
appears first or differs from the round before, not on every round.

| Line | Form |
| --- | --- |
| An owner host taken for lost | `` tick <n>: act: owner host <h> of shard <s> taken for lost: instance <i>, volume <v>, read <verdict>; standby host <b> reports kind=<k> outcome=<o> check=<c> age_us=<a>; the provider lists it <state>, first shown so at_us=<t>; at_us=<t> `` |
| A step carried out | `` tick <n>: act: step <kind> shard=<s> host=<h> volume=<v> answer=<verdict> `` with ` reply=`, ` reclaim=` and ` replaced=` where the step gave one, then ` at_us=<t>` |
| A standby chosen | `` tick <n>: act: standby chosen: shard=<s> host=<h> volume=<v> at_us=<t> `` behind the `Designate` step that named it |

The first line states what the service read for the lost host: the
standby's refused takeover with its age, from the standby's report
entry of the shard's volume, and the provider's state of the host with
`at_us` of the first round whose listing showed that state. A standby
with no such entry reads `holds no report entry of the shard's volume`,
and a host the listing does not hold reads
`the provider's last listing holds no row of it`.

Further lines: the words' judgment for a directory version, the round
that is not carried out, a provider answer of this service's own (below),
a round whose step returned at or past `tick_us`, and the last line of
the run.

### What the start does for each step

The start carries out the takeover's road: it ends a lost owner's
attach entry, asks for the volume's detach, records the entry gone or
writes the deposed owner's mark behind two settled lists, reserves,
records an attach, attaches, and names a standby. Every wait of the
fence, every budget of calls and writes, every settle time and every
alarm is the zone loop's own
(`crates/kestrike/src/failover/zone_loop/actuate.rs`): the start adds no
wait, no retry and no second sender. Each attach and detach goes out at
most once in a step, a reply that did not come is unknown, and the loop
lists again before it asks again.

| Step of a plan | This start |
| --- | --- |
| `Reserve`, `Release`, `RecordAttach`, `Designate`, `End`, `ReleaseAttach` | Carried out: store writes of the loop. |
| `Attach` | Carried out: one `AttachVolume`. A refusal of the provider is the step's wait `AttachRefused`, which doubles up to the loop's bound, and the road of the other steps goes on. An attach of this start is a standby's enrollment: while the refusal lasts the shard reads `enrolling` with no enrolled standby, past `attach_stuck_us` the row `enrolling-past-stuck-bound` fires as a ticket ([the standby-capacity guide](../runbooks/failover/RB-route-standby-capacity.md)), and ahead of that bound no row fires for the refusal. |
| `Detach` | Carried out: one graceful `DetachVolume`, for a takeover's deposed owner, for an ended or relisted entry and for a leftover. |
| `Replace` | For a shard with no receipt, the loop's writes that need no create run as the loop has them, and every create is refused, so no receipt is written. A shard that holds a receipt that has not ended holds the whole round. The detach that a displaced instance's witness asks for is turned down. |

While its build writes no loss fence's mark, the service plans and does
not act: that premise alone keeps every detach behind a loss fence from
the provider, and no build outside the kernel crate's tests writes the
mark. Two rules of an acting start stand beside it, and each does less.
A round in which a listed shard holds a receipt that has not ended is
not carried out ([What holds a round](#what-holds-a-round)), so no round
reaches the request that a replacement's own fence makes for the volume
it displaces; a receipt under a correlated hold is such a receipt, and
its release stays a person's
([RB-correlated-hold](../runbooks/failover/RB-correlated-hold.md)). And
the start's own adapter, the last place ahead of the provider, turns
that request down, sends nothing, answers the loop that the outcome is
unknown, and prints
`` act: this service turned down the detach that the witness of a displaced instance asked for, of volume <v> and instance <i>, and sent nothing: <k> such requests in this run ``.
Neither rule reaches two detaches that go on from an earlier writer's
loss fence, and an acting start would send both: a leftover's, of an
instance that a retired volume still lists behind a replacement whose
receipt has ended, and the `Detach` step's behind an end that a loss
fence wrote. The loop sends a detach from three places:
`crates/kestrike/src/failover/zone_loop/reclaim.rs` for a leftover and
for the `Detach` step, which go through the adapter, and
`crates/kestrike/src/failover/zone_loop/replace.rs` for the displaced
volume's instances, which the adapter turns down.

This start creates no volume. Its provider refuses every layout, so a
step that would start a create writes no receipt and ends at the loop's
alarm on each round. A shard that already holds a receipt of a
replacement that has not ended holds the whole round, so an issued
receipt stays issued. Neither is a wait: such a shard stays as it is
for a person. The round prints
`` tick <n>: act: this service creates no volume: its provider refused <k> layouts in this round, and each step that would create one stays at its alarm ``.

This start hands no request to an owner host. Its sink answers each
request as not acknowledged and counts it, and the line reads
`` tick <n>: act: this service hands no request to an owner host: its sink answered <k> requests `Unknown` in this round ``.
The deploy phase is the one reader of the sink, and the service opens
none, so no round of it reaches the sink.

The service nominates nobody: which standby takes a shard over stays
with the host agents.

### An end in the middle

A stop of the service between two of its writes and calls costs time
and nothing else: the next start holds no memory of the run, reads the
zone again and goes on from what the table and the provider show. The
loop reads its stop flag between rounds alone, and each attach and
detach is one blocking request inside a round, so behind the service's
end no call of it is open at the provider. Its last line reads
`` act: the service ends with no call of it open at the provider: its last call was <call>, answered <reply>, in the round that returned at_us=<t> ``,
or `` it sent no attach and no detach ``. What the provider still does
with a request that it took is bounded by the settle time of a detach
request (REQUEST-SETTLE in `actuate.rs`). A start over another table
carries nothing over: the start keeps no state outside the process but
the watermark of the state directory, which the run withdraws under as
before.

| The run ends behind | The next start | Case |
| --- | --- | --- |
| the write of the zone's record, ahead of a step | reads its own host's number in the record and writes it back | `a_start_goes_on_over_its_own_record_and_takes_another_s_over_by_the_matching_word_alone` (`tests/acts.rs`) |
| the first of the two writes that end the owner's attach entry | writes the shard back ahead of the detach | `a_restart_between_an_ends_two_writes_writes_the_shard_back_ahead_of_the_detach` (`zone_loop_tests/confirmed_ends.rs`) |
| the end of the owner's attach entry, a detach request, or the first settled list | finds the entry ended, holds no memory of a request, and takes the detach and the mark behind two settled lists of its own | `an_owners_ended_entry_takes_the_detach_and_the_mark_with_no_end` (`zone_loop_tests/takeover_fence.rs`) |
| the mark or the gone entry | finds it written | the same case's last state |

Inside one run, a write of the zone's record whose reply did not come
and a detach whose reply did not come each leave a round that the next
round goes on from
(`an_unanswered_write_of_the_zone_s_record_ends_its_round_and_the_next_round_reads_first`,
`an_unanswered_detach_is_asked_again_behind_a_list_and_the_settle_time`).
No case stops the service's own process in the middle of a road and
starts it again: the rows above rest on the zone loop's cases, under
`crates/kestrike/src/failover/`, and on the start's empty memory.

### The role and the user of a start that acts

A start that acts sends three actions more than the planner's five. A
lab deployment that sets `lab_acts` grants the service's role, beside
the reads of [Deployment](#deployment):

- at the provider, to attach a volume of the zone to an instance of the
  zone and to detach one (`ec2:AttachVolume`, `ec2:DetachVolume`), and
  no create, delete, tag or modify of a volume;
- at the store table, to put an item under a condition
  (`dynamodb:PutItem`), and no delete.

A role without `dynamodb:PutItem` carries nothing out: the round's
write of the zone's record is refused, and the round's line says so.
This guide makes and changes no role. The service runs as the user that
holds the owner's state directory on its host, since it reads that
host's assignment and host key.

### What a round of a start that acts costs

A round is the survey and then the step. The step adds, at the most,
`writes_per_tick` store-writing steps, `calls_per_tick` provider calls
and the attachment lists that the steps read, and ahead of them the one
read or write of the zone's record. The loop begins no spend `tick_us`
or more behind its survey (CALL-IN-TICK), so a round ends late by one
call's deadline and no more, and a round whose survey alone takes
`tick_us` carries nothing out. The step runs ahead of the round's
publish, so a status is published later by the step's time. A round
whose step returned at or past `tick_us` prints
`` tick <n>: act: the round's step returned <a> us behind its survey's start, <b> us of them its own, at or past tick_us (<c> us) ``.
Set `tick_us` with room for the step, as
[step 4 of RB-activation](../runbooks/failover/RB-activation.md#step-4-the-service-has-a-report-source)
asks.

### The cases of the acting start

`crates/kestrike-reconciler/tests/acts.rs` is compiled under the lab cfg
alone and runs the service's own loop, in a process of its own for each
case, over stand-ins of the store's table and of the provider, with the
report source, the words' judgment and the fence mark's premise given as
values by the case. Its first case plays a lost owner's road: the owner
host stops, the standby's report states its refused takeover, and the
service ends the owner's attach entry, asks for the detach, waits out
two settled lists and writes the deposed owner's mark, with no command
of a person. No lane command builds the target, and no lane holds its
cases: run
`cargo test --locked -p kestrike-reconciler --test acts` by hand in a
build under the lab cfg, whose flags and marker
[the lab step of the CI guide](ci.md) states, and read its count, since
the target holds no case in a build without the cfg. Run
`cargo test --locked -p kestrike-reconciler` in a build without the lab
cfg beside it, whose cases hold the setting's refusal and the planner.

What those cases do not show on this tree: a build that itself writes
the loss fence's mark into a receipt, a source of host reports of the
tree, a judgment over the hosts' words of the tree, and the program
going on with every premise read from its own build.

## Name service and network path

The run reaches three places and no other: the store at
`dynamodb.<region>.amazonaws.com` and EC2 at
`ec2.<region>.amazonaws.com`, each over TLS on port 443 for the
configured `region`, and the instance metadata service at its link-local
address, over plain HTTP on port 80. It connects to each directly, so its
host needs a direct route to each. The build takes no proxy and no trust
anchor from its host. No proxy variable of its environment changes where
it connects. It reads no trust store of the host: its trust anchors are
the public authorities compiled into the binary.

The run resolves an endpoint's name through the host's C library: the
resolver file and the name service switch. A lookup sends two queries,
for the IPv4 and the IPv6 addresses, and returns when both are answered.
Each of the run's three clients, the store's and the two EC2 listings',
keeps one answer that holds an address, that of the lookup that began
last among those that held one. A request takes the
kept addresses while they are younger than 30 s and waits for no lookup.
From an age of 5 s, a request also starts one lookup that renews them,
on a helper thread, one at a time for each client. So in the steady
case, where each request finds an answer younger than 30 s, a tick at the
default `tick_us` of 10 s whose requests to a client end within 5 s runs
one lookup for that client, at any number of shards, and that lookup has
about 20 s to answer before the kept answer ends at 30 s. A renewal that
fails leaves the answer's age as it is, and the next renewal starts 5 s
or more after the start of the one that failed. The ages count the time
the host runs.

A request waits for a lookup only where its client keeps no answer
younger than 30 s: at the client's first request, and behind 30 s in
which no lookup answered. That wait runs inside the call's own deadline,
one second for a store read and ten for a listing
([Tick timing](#tick-timing)), and a call whose lookup has no answer by
then fails with no request sent. So:

- At a start, each of the open's two `DescribeTable` calls waits for a
  lookup of its own inside its one second. The C library asks a silent name server again
  after `timeout` seconds, 5 by default and 1 at the least the resolver
  file can set. A first name server that stopped answering, ahead of a
  live one, therefore ends every start at exit 1, while the host's own
  tools still resolve the name.
- Under a run, a lookup that is lost, answered late or answered by a
  second name server fails no read while the kept answer serves. A name
  service that gives no answer for 30 s leaves each read to fail at its
  lookup until a lookup answers.
- An endpoint whose address changes while the earlier address refuses
  connections fails the requests that open a connection to the kept
  address. A request that takes a kept answer of 5 s or older starts the
  renewal where no renewal started in the 5 s before it. A new connection
  takes the addresses of the kept answer, the answer of the lookup that
  began last among those that held an address: a renewal that answers the
  new address moves each new connection there until a lookup that began
  later answers other addresses.

The connections to the store and to EC2 are TLS, and the run accepts a
certificate only where the chain that the server sends leads from it to
one of the run's trust anchors, and it names the endpoint. A request that
takes a kept address makes the same check, since the kept answer
supplies the address alone. Where the network path answers for the
endpoint with a certificate of a private authority, as a proxy that
inspects TLS does, every call ends at its handshake, also on a host
whose trust store holds that authority and whose other tools connect.

What a failure of the name service or of the path reads as:

- At a start the run exits 1 with
  `store table ...: DescribeTable call failed: Fault { ..., stage: Connect, step: <step>, kind: <kind>, ... }`.
  The line names the table and the host the open asked, as
  `store table "kestrike-store" at dynamodb.us-east-1.amazonaws.com`.
  `step` names the part of the connection's setup the call ended in,
  with no request byte sent:
  - `lookup`: the lookup of the name. `TimedOut`: it had no answer
    inside the call's second. `Uncategorized`: the name did not resolve,
    by a missing resolver file, an unreachable name server or a negative
    answer. A name service that works gives the negative answer for a
    name that does not exist, which a `region` that names no region
    builds ([Configuration file](#configuration-file)): read the region
    in the host the line names. `WouldBlock`: the lookup did not start, since the unit's task
    limit let no lookup thread start or lookups that had not returned
    held the client's four lookup threads. `TooManyOpenFiles`: an open of
    the lookup met the process's descriptor limit
    ([Deployment](#deployment)).
  - `connect`: the TCP connect to a resolved address. `TimedOut`,
    `ConnectionRefused` and `NetworkUnreachable` name the connect's own
    end.
  - `handshake`: the TLS handshake. `TimedOut`: the peer stalled.
    `InvalidData`: the peer answered with something other than TLS, or with
    TLS that the client refused for a cause other than a certificate or an
    alert.
    `UnexpectedEof`: the peer closed the connection.
  - `unknown-issuer`: the TLS handshake ended at a certificate whose
    chain, as the server sent it, leads to no trust anchor of the build.
    Its `kind` reads `InvalidData`, as does that of each cause below.
  - `expired`, `not-valid-yet`: the TLS handshake ended at a certificate
    whose dates do not hold the host's wall clock. A host whose clock is
    wrong reads a sound certificate so: `not-valid-yet` under a clock that
    runs behind. A clock that runs ahead of the credentials' `Expiration`
    ends the call at its credential read first, with `InvalidData`
    ([Credential read](#credential-read)).
  - `not-valid-for-name`: the certificate names another host than the
    endpoint. `bad-certificate`: it fails another check.
  - `alert-<code>`: the peer ended the handshake with the fatal alert of
    that code in the TLS alert registry. 40, `handshake_failure`, is a
    peer that accepted no set of the parameters the run offered, as one
    that shares no cipher suite with it.

  A line with `stage: Connect` and no `step` names no part of the setup:
  the call ended before its lookup, or at a setup error that carries no
  step. A `TimedOut` names the step that reported the timeout, which at
  `connect` can be one address's share of the time left, so read
  `elapsed` for how long the call ran; the steps ahead of it drew on the
  same deadline.
- Under a run a failed listing names the step in its line, as
  `tick <n>: instances: DescribeInstanceStatus failed at Connect (step: lookup) after <time>: <kind>`,
  with the steps and kinds above.
  Under a run the tick's line of the store's failed reads ends with its
  first call that ended before a complete reply, with the same `stage`,
  `step` and `kind` ([Failed reads](#failed-reads)). The status line
  leaves the source out of `complete=`, the shards whose reads failed
  read `Unobserved` with the blocker `StoreUnavailable`. A tick that
  lasts longer than `tick_us` ahead of its publish, by a lookup wait or by
  any other cause,
  prints `tick N took ... us, longer than tick_us`, unless the run ends in
  that tick ahead of the line ([Tick timing](#tick-timing)).

Two reads on the reconciler's host tell these apart from a store or a
provider that fails. Make each a few times, since one answer in many can
be the slow one, with the shell variable `region` set to the configured
`region` and `service` to the endpoint that the failed line names:
`dynamodb` for a line of the store, `DescribeTable` at a start and
`GetItem` under a run, and `ec2` for a listing's line,
`DescribeInstanceStatus`, `DescribeVolumes` or `DescribeVolumeStatus`.
The block is one command: where `service` or `region` is unset, the shell
prints that variable's name with `parameter null or not set` and runs
neither read. Each read runs under `timeout 10`, the limit that the
runbooks' steps give it: a read that the limit ends prints no address or
no issuer, and is read as one that gave none.

```sh
endpoint="${service:?}.${region:?}.amazonaws.com" && {
  time timeout 10 getent ahosts "$endpoint"
  timeout 10 openssl s_client -connect "$endpoint:443" -servername "$endpoint" \
    </dev/null 2>/dev/null | openssl x509 -noout -issuer -subject
}
```

The first asks the host's name service through the C library, as the
run's lookup does: a time of a second or more, or no address, is the name
service's fault. One reading is the configuration's: where the read
prints no address at once and
`getent ahosts ec2.us-east-1.amazonaws.com`, the name of an endpoint that
exists, prints addresses on the same host, the name service answers, and
the configured `region` builds a name that does not exist. `getent ahosts` asks for the address families in which
the host holds an address beyond its loopback's, and the run asks for
both, so on a host with no IPv6 address it can answer at once while the
run waits for an IPv6 query that the name server drops. `getent ahostsv4`
asks for IPv4 alone and can answer at once where the run's lookup waits.
The second
prints who signed what the endpoint presents: an issuer that is no
public authority is a path that re-signs TLS.
