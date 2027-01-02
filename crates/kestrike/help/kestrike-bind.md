Binds the configured volume's NVMe controller, the dataplane ENI, or
both to `vfio-pci` for Kestrike, or releases them back to their
kernel drivers.

```text
kestrike-bind --wc-manifest <file> <devices> [--allow-no-iommu] [--earlier-boot] [--owner-file <file>]
    [--state-dir /run/kestrike] [--other-state-dir <dir>]...
kestrike-bind --release [--volume vol-0123456789abcdef0 [--detached] | --record <identity>]
    [--state-dir /run/kestrike] [--other-state-dir <dir>]...
kestrike-bind --move-kept --state-dir <dir>
kestrike-bind --help
kestrike-bind --version
kestrike-bind format-set

<devices> is <volume>, <eni>, or <volume> <eni>:
<volume>  --volume vol-0123456789abcdef0 [--kind <ebs|nvme|hdd>] [--serial <text>]
<eni>     --eni eni-0123456789abcdef0 --peer <ipv4> [--peer <ipv4>]...

<identity> is nvme.volume=<id>,nvme.bdf=<address>,eni.id=<id>, each value as
the record printed it at the read on which the release was approved: the first
two for a record of a controller alone, and the last for a record of an ENI
alone.
```

`--state-dir` names the state directory, `/run/kestrike` where the option
is absent, which the tool creates with mode 0700 where it is missing. For
a volume that a `kestrike-soak` run follows, `--state-dir` names a
directory of mode 0700 that belongs to the user that runs the soak, under
ancestors that only root or that user can write, outside `/run` and
`/var/run`: a reboot empties those two, and the soak refuses a state
directory under them. The bind admits a directory that root owns and
alone can write, so one directory passes both where the soak runs as
root. The default `/run/kestrike` serves a bind that no soak follows.

The options stand in any order. A bind names a volume, an ENI with one
`--peer` or more, or both; each `--peer` and each `--other-state-dir`
takes one value and stands once for each. An ENI bind takes 1 to 65,535
`--peer` options, repeats included, and the bind refuses more with
`Request`. It refuses with `Request` as well a `--peer` that names no
single station: the unspecified address `0.0.0.0`, a loopback address
(127.0.0.0/8), a multicast address (224.0.0.0/4) or the limited
broadcast address `255.255.255.255`. Either refusal stands ahead of the
bind's checks of its devices: the bind then publishes no record, writes
no driver file, changes no neighbor entry and moves no device. A peer of
none of these classes may lie outside the ENI's subnet: the bind admits
it, with the subnet's router as its next hop.

`--help` or `-h`, read where an option's name stands, prints this text on
standard output and exits 0 ahead of the privilege check, the PID-namespace
check, the state directory's check and every lock, read and write. An
argument that the parser refuses ahead of it is refused first, with exit 2;
behind it the parser reads no argument, so help wins over a later argument
and over the checks of the request as a whole, `choose one action` among
them. Behind an option that takes a value, `--help` is that value:
`--wc-manifest --help` names a file `--help`. Where standard output refuses
the text, the tool exits 1, and writes `kestrike-bind: the help text:
<error>` on standard error where standard error takes it.

`--version` or `-V`, at any place on the command line, a value's place
included, answers ahead of `--help` and of every other argument and check.
One command line takes neither answer: where the first word is
`--earlier-boot`, each of `--help`, `-h`, `--version` and `-V`, at any
place, exits 2 with the usage line and no answer.
It prints `kestrike-bind <revision>` on standard output, then one line for
each format this build of the tool declares for `--version`,
`family=<name> reads=<low>-<high> writes=<low>-<high>`, and exits 0. Every
shipped binary but `kestrike-owner` answers in this form with its own
lines. A line holds `reads=` for a format the binary reads and `writes=`
for one it writes, each with the lowest and the highest version, which are
equal for one version. `<revision>` is the commit the build recorded, with
`-dirty` behind it where a tracked file of the built tree differed from
that commit. A build records the revision its command gives it in
`KESTRIKE_SOURCE_REVISION`, read from the checkout's own repository at the
checkout's root:

```sh
revision="$(GIT_DIR=.git git rev-parse --verify HEAD 2>/dev/null)" || revision=
if [ -n "$revision" ]; then
    changed="$(GIT_DIR=.git git --no-replace-objects -c core.useReplaceRefs=false --no-optional-locks status --porcelain --untracked-files=no)" || exit
    [ -z "$changed" ] || revision="$revision-dirty"
fi
KESTRIKE_SOURCE_REVISION="$revision" cargo build --locked --release -p kestrike --bin kestrike-bind
```

A `cargo build` that is given no `KESTRIKE_SOURCE_REVISION` builds each
program it builds `unrecorded`: beside this command it leaves every other
program so, and where it runs later it builds `kestrike-bind` again without
its revision.

The build checks the value's form alone, and the tool prints it as given:
the revision is the builder's statement of the source. The command reads
the checkout once, ahead of the build, through the index, and compares it
with the commit as the repository stores it, whatever a replacement ref
names in that commit's place. Its status read
passes over a file that changes while Cargo runs, an entry marked
assume-unchanged or skip-worktree, and an edit that a clean filter maps
back to the committed bytes. Where the builder's environment holds
`GIT_WORK_TREE` or `GIT_INDEX_FILE`, the status read compares the work tree
or the index that variable names, so `-dirty` speaks for that tree or index
while Cargo builds the checkout's files. The command's first line gives
the empty value where the read of `HEAD` fails, also in a shell that exits
on a failed command.

A build given no value or the empty one, as in a source archive with no
`.git`, succeeds and prints `kestrike-bind unrecorded` with the same format
lines, names `KESTRIKE_SOURCE_REVISION` on standard error and exits 1. A
value of another form than 40 or 64 lowercase hexadecimal digits with an
optional `-dirty` fails the build. Where standard output refuses the text,
the tool exits 1, and writes `kestrike-bind: the version text: <error>` on
standard error where standard error takes it.

`format-set`, as the first argument alone, prints on standard output the
format set this build declares, under the SHA-256 of the regular file at
`/proc/self/exe`, which on the kernel's own `/proc` is the file the kernel
started, this program's own executable where the program is
started by its path, and in the form `kestrike-inspect format-set` prints
its own, and exits 0. Where the executable could not be read it prints no set and
exits 2, and where the set could not be written it exits 2; one line on
standard error, `kestrike-bind: format-set: ` and the cause, says which. The
status stands whether or not that line went out, and the line is a best
effort: a process that cannot prepare the writer of its line, or whose
standard error does not take it, prints none. It
is read ahead of the parser and of the privilege check, opens no state
directory and changes nothing. A word behind `format-set`, `--help` and `-h`
among them, is refused with the usage line and exit 2, and no set,
except `--version` and `-V`, which answer the version. The
word is read as the first argument alone: in every other place the parser
reads `format-set` as it reads any text there.

`--kind` states what the volume is, `ebs` when absent. `--serial` states
the controller's serial. The bind finds the controller by the stated
serial, or by the `vol` form of the volume ID where none is stated, among
the controllers on the kernel's `nvme` driver, and refuses with
`identity: not-found` where none of them reports it, as where the volume
is not attached, where the serial looked up is another than the one its
controller reports, or where its controller is bound to another driver,
as a bind under another state directory leaves it on `vfio-pci`. Of a
controller it found whose model and PCI pair match a row of the kind, a
controller of an EBS volume (kind `ebs`, or
`hdd` on an EBS volume) reports the volume ID as its serial, and the bind
refuses a stated one with `serial-stated`; a controller of instance
storage (kind `nvme`, or `hdd` on instance storage) takes the stated
serial, and the bind refuses its absence with `serial-missing`. With
`--serial`, `--volume` needs `vol` or `vol-` followed by 1 to 17
lowercase hexadecimal digits. The bind refuses a statement the
controller's model, PCI pair or serial contradicts and prints the
refusal's code with what it read. Kind `ebs` has one row: the model
`Amazon Elastic Block Store` on the PCI pair `1d0f:8061`. Under `ebs`
the bind refuses a controller of that model on any other pair with
`kind-pci`, and no option binds it: where no row of any kind names the
pair read, the remedy lists the rows of the stated kind alone and gives
the escalation. A virtualized instance showed `1d0f:8061`; one
bare-metal instance showed `1d0f:0065` on its data volume and
`1d0f:0061` on its root volume.

`--allow-no-iommu` is an option of a bind. On a host with no guest IOMMU,
a bind needs both `/sys/module/vfio/parameters/enable_unsafe_noiommu_mode`
at `Y` and `--allow-no-iommu`, and refuses with `Posture` without either;
on a host with a guest IOMMU it refuses with `Posture` where that parameter
is `Y`, with the option or without it. The option states the deployment's
approval of no-IOMMU operation for this host; the bind reads the parameter
and leaves its value as the host set it.

`--earlier-boot` is an option of a bind: the bind takes the place of the
state directory's record of an earlier boot, and runs only over such a
record that names its devices, as stated below for a bind behind a
reboot.

`--owner-file` is an option of a bind that names an ENI: the absolute path
of the configuration of the owners that share one drive. A bind with
`--state-dir <root>/owner.<k>` below the record of a drive needs it, and
every other bind refuses it. The bind plans that owner from the file,
whose `state` is `<root>`, and judges the host for all of the file's
`owners` at once: their budgets against `MemTotal`, their processors
against those that the command itself may run on, and the free hugepages
of 2 MiB against the sum of their arenas and of the native environment's
heap, 1,974,208 bytes for its probe and 622,016 for each owner's port. A
host that lacks one of them, a file that does not load, and an option that
is missing or out of place end the bind at exit 1 with one line,
`owners: <refusal>`, which names the sum and what the host has. The bind
has then checked no device and written no driver file and no record. The
judgment holds nothing
for the later start, which finds the host as it is by then.

An owner binds its volume and its ENI; a client binds its ENI alone. Each
`--peer` names a peer's IPv4 address, whose next-hop MAC the bind records.
Each `--other-state-dir` names another owner's state directory on this
host; a bind or release of a device that its mappings file holds, by
the rule under `OtherOwner`, refuses before any driver write or record
change. A read error on such a
mappings file also fails the bind or release before any driver write.
For each such directory the kernel must report a local file system type,
as for the state directory: the tool reads the type on the directory it
opened, ahead of the mappings file, and another type or a failed read of
the type also fails the bind or release before any driver write. The
tool then judges the directory it opened and, behind it, the mappings
file it opens there, since another owner on the host can run as another
user than this tool: the directory's owner is that owner's user, and the
tool reads no record in a directory that its group or other users can
write or whose owner reads as the overflow user ID, and takes a mappings
file there only where root or the directory's owner owns it and neither
its group nor other users can write it. A release, and a bind with
`--earlier-boot`, take the mappings file of their own state directory
under the same rule, with root and the state directory's owner: the tool
writes that file with mode 0600, and a file that another user owns or
can write could hold another user's lines. A
release whose own state directory holds no mappings file ends ahead of
every read of an `--other-state-dir`: with neither `--volume` nor
`--record` it prints
`nothing to release` and exits 0.
The manifest names the approved write-combining kernel and VFIO modules;
`--wc-manifest` names the manifest file itself, which the tool opens with
`O_NOFOLLOW`. The deployment that approves the host's kernel and VFIO
modules writes the manifest, as a file root owns and alone can write. The
manifest is UTF-8 text of one `key=value` line each:

```text
kernel=<release>
config_sha256=<hex>
patch=<text>
module=<name>:<file>:<sha256>:<srcversion>
```

`kernel` is the running kernel's release as `uname -r` prints it,
`config_sha256` the SHA-256 of `/boot/config-<release>` in lowercase
hexadecimal, and `patch` the patch revision; each of the three stands on one
line, with a value that is not empty and holds no `=`. A bind records
`patch` in the mappings file as `wc.patch`, the dataplane's startup report
carries it on its `wc` line, and the deployment that approves the modules
names it; the host checks read `kernel`, `config_sha256` and the `module=`
lines, and a manifest that differs in `patch` alone gets the same answer
from each of them. The tool gives `patch` no meaning: it takes any text
of that form and compares it with nothing on the host, so a deployment
whose kernel carries no patch revision still writes the line, with a
label of its own. A `patch` that ends in a carriage return, which a last
line with no line feed behind it can hold, passes the parser and fails
the bind at its `mappings` step, before any driver write: the record
would not read back as written. One `module=` line stands for each approved module:
its name as `/sys/module` lists it, of ASCII letters, digits and `_`;
its uncompressed file by an absolute path;
that file's SHA-256 in lowercase hexadecimal; and the `srcversion` the file
declares. `:` separates the four fields, so no field holds one. A module
line's value holds no `=`, and no module stands on two lines. A `;` in a
module's name breaks the name rule, and one in its digest matches no file;
the mappings file separates modules with `;`, so a bind whose module line
reaches the record with `;`, as in its file path, fails at its `mappings`
step, before any driver write. A line
of whitespace alone is skipped, and every other line or key is refused.

The manifest holds a line for `vfio_pci` in every case: a bind refuses with
`Wc(Loaded("vfio_pci"))` a manifest that holds no `module=vfio_pci:` line.
It holds a line for `vfio` and for `vfio_pci_core` where the host loads
them: a bind refuses with `Wc(Loaded("<name>"))` where one of the two is
loaded, or its load state cannot be read, and the manifest holds no line
for it. Each module the manifest lists must be loaded and report the
`srcversion` of its line, and a bind refuses with `Wc(Loaded("<name>"))`
the first that does not. A loaded module other than those three,
`vfio_iommu_type1` for one, needs no line. At a bind each listed
module's file must hash to its line's digest and declare its line's
`srcversion`: once the kernel,
interface and loaded checks pass, a bind refuses with
`Wc(Module("<name>"))` the first listed module, in the manifest's order,
whose file cannot be read or does not.

Run as root in the host's PID namespace. The state directory and every
directory above it, the manifest and each approved module file must be
root-owned and writable by root only.
For the state directory, and for every entry on the way to it, the kernel
must report a local file system type: tmpfs, ext2, ext3, ext4, XFS, Btrfs,
F2FS, bcachefs or overlayfs. The manifest must be a regular file on one of
those file system types: the tool refuses with `Manifest("file system")` a
manifest on another type, and with `Manifest("file")` a path that names a
symbolic link, a FIFO, a socket, a directory or a device, a manifest whose
open, file system type read, `fstat` or read fails, and one that holds more than
1,048,576 bytes. The state directory's file system must take
an unnamed file (`O_TMPFILE`): a bind stages its mappings record in one,
and refuses at its `mappings` step, before any driver write, where the
file system refuses that open. A volume owner gives `--state-dir` a 0700
directory outside `/run` and `/var/run`, on ext2, ext3, ext4, XFS, Btrfs,
F2FS, bcachefs or overlayfs: the owner's attach of the volume refuses a
state directory on tmpfs and one in `/run` or `/var/run`, the
default `/run/kestrike` among them, so a bind there moves the device and
the attach then refuses. The running
kernel's configuration leaves `CONFIG_IOMMUFD` and
`CONFIG_VFIO_DEVICE_CDEV` unassigned, and holds `CONFIG_VFIO_IOMMU_TYPE1`
at `y` or `m` on a host with a guest IOMMU and `CONFIG_VFIO_NOIOMMU` at `y`
on one without; a bind and a release that restores devices refuse another
configuration with `Wc(Interface("<symbol>"))`, and a release that clears
the record of an earlier boot reads no configuration. A bind needs
`vfio-pci` registered as a
driver, and refuses with `Posture` without it, and needs each device it
moves alone in its IOMMU group, or without a group on a host with no guest
IOMMU, and refuses with `Group` otherwise.

For an ENI a bind and a release read the host's links and routes as
`ip` prints them, and refuse the listings they cannot take whole. Both
need the `ip` of iproute2 6.2.0 or newer: a bind reads `ip -V` ahead of
its first other `ip` process and refuses an older `ip`, a version
line it cannot read, or a run of `ip -V` that fails or writes to its
standard error, with `version`, and a release that restores an
ENI reads it ahead of
its first driver write and fails at its `network` step with the
mappings file kept. The version is compared as three numbers, so 6.10.0
stands above 6.2.0, and the floor stands above the release that first
printed a device's alternative names in a link listing. It also stands
above the releases whose `ip` copies a host route's destination onto
itself as it prints a route, iproute2 5.12.0 to 6.1.0, which leaves
what such an `ip` prints there undefined; 6.2.0 formats that text in a
buffer of its own. The stock `ip`
of Ubuntu 24.04 and of Debian 12 is iproute2 6.1.0, which a bind and a
release refuse: a host of either release binds an ENI only with an `ip`
of 6.2.0 or newer, and a record of this boot that holds an ENI, written
under 6.1.0 on such a host, is
released only once the host holds one. A bind of an ENI needs one
thing more of its `ip`, which `ip -V` does not show: that it prints the
kernel's own message for a request the kernel refuses, as an `ip` built
with libmnl does. With an `ip` that prints none, no next hop is shown
free of a proxy entry and each bind that resolves a next hop is refused,
as stated under `Unverifiable` below, beside a command that tells. A
release, and
a bind that names no ENI, look no proxy entry up. The tool starts the
first `ip`
it finds in `/usr/sbin`, `/usr/bin`, `/sbin` and `/bin`, in that order,
and reads no `PATH` of its caller: that `ip` is the one held to the
floor, an older `ip` in an earlier of the four directories hides a
newer one in a later, and an `ip` in another directory, as
`/usr/local/sbin`, is never run. A bind and a
release that name no ENI start no `ip`, and a release that clears the
record of an earlier boot starts none either: it meets no floor and
stands under its own checks.
A listing beside which `ip` writes to its standard error ahead of an
exit of success is a failed read, as `ip` writes there for a listing
the kernel flagged as interrupted, for a dump it reports as ended early
and for a reply that reached it cut short, and so is a listing whose
bytes are no valid UTF-8: a bind refuses, and the replay of a release
that read it fails at its `network` step, ahead of the commands that
would rest on the listing. A read of routes or of rules is made as
several runs of `ip`: each of the three programs of a bind's capture that
list routes and rules and a
release's route read runs `ip` again on the same commands, six runs at
the most, until two runs that count print the same listings, with no
run that counts between them, the count of
seconds of an expiry and a route's flags `linkdown`
and `dead` apart, and in a listing of JSON what the paragraph on the
IPv6 listings below names beside them, and hold each line or element
a run before them printed. In a printed listing the word behind `dev` is a
device's name and counts whatever it spells, and a rule's line counts
as printed. The word `dev` is known by its spelling: where a names
file gives a table, a protocol, a scope, a realm or a type of service
the name `dev`, that operand is taken for the word, and the word
behind it for a name. A run of the IPv4 listings is one `ip` process for each
listing, which takes its command as arguments and under no `-batch`:
`ip` asks the kernel for a strict route listing only so, and a listing
that is not strict walks each route's cached exceptions and can leave a
route out behind them, in every run alike, on a host that nothing
changes. Each such listing may print 1 MiB. Every run counts but a run of a capture's IPv6
program that the counts below moved across, so in every other read
the two are two runs in a row. A read of which none do is a failed read as well:
a bind refuses with `ip`, and the replay of a release fails at its
`network` step with the mappings file kept. Two runs that agree and
lack a route that a run before them printed, as a route is that leaves
its table between two of the runs, do not settle the read: it runs on,
and fails where no two later runs agree and hold that route inside the
six; the next
read finds a table without it. A route that left ahead of every run's
listing of it stands in no run, so no later run has to hold it; on IPv6
its deletion can still move the counts below and keep a run from
counting. On a host with IPv6 a capture
also reads the kernel's counts of the IPv6 route tables,
`/proc/net/rt6_stats`, ahead of the first run of its IPv6 program and
behind each run, and takes a run of that program only where the counts
stood still across it: a run they moved across does not count and is
made again, inside the six, what it printed still has to be held by
the two runs that agree, and a reading of the counts that fails around those runs
fails the capture with `ip` as well. A bind checks the interface's
IPv6 routes behind its capture and reports that check first, so it
refuses with `ipv6_route` in the place of `ip` where the counts still
cannot be read at that check, as under a mount that came to cover them
during the capture and stays; a host whose counts cannot be read at all is
refused ahead of those runs, with `ipv6_route` or `addresses`. Of the file's
seven counts the capture compares four around those runs: the third,
the fifth and the sixth move with traffic while no route is deleted
and are left out there. The reads of the kernel's own listings of the
IPv6 routes and addresses, which those two words refuse, compare all
seven. A
bind reads the proxy neighbor entries of the host the same way,
as runs of `ip` that must print the same entries twice in a row and
hold each entry a run before them printed, and
the other neighbor entries of the ENI in one run behind them: two
runs that agree and lack a proxy entry that a run before them printed
do not settle the read, which runs on, and the bind is refused with
`neighbors` where no two runs in a row agree and hold each entry
printed before them inside the six; a run that lacks an entry
those two list costs a further run. Two runs that each lack the same
entry agree, and proxy entries that leave in another network namespace
can make them lack it with no trace in either run: the kernel counts the
entries of every namespace toward the place it resumes a listing at
and prints those of the bind's own alone. These listings therefore show
no entry absent, and behind them, in each of its reads, the bind asks
the kernel for the proxy entry of each next hop by its address and the
ENI's device, as `ip -4 neigh get proxy <ip> dev <name>` does, the next
hops an earlier read resolved among them. It takes a next hop's MAC
only where the kernel answers that it found no such entry on that
device or on no device. An entry the bind reads from the kernel's
answer refuses it with `Neighbor(<ip>)`, as a listed one does; an entry
on another device alone refuses nothing; and every other answer refuses
it with `neighbors`. The kernel answers a lookup from one pass over its
table, with no listing to resume. Through Linux 6.16 that pass holds
the table's lock, and its answer is the table's at one instant. At 6.18
it runs beside changes of the table: it finds each entry that stands
through the pass, and where one proxy entry of a next hop takes the
place of another during it, as one on no device that on the ENI's
device, it can find neither. So the host's proxy entries must stand
still through a bind: one replaced during a lookup can be missed, the
lookups are no snapshot with the listings, and a proxy entry added
behind the last of them is not seen by the bind. A read also takes the
interface index of the
device that carries the ENI's name on the ENI's PCI function, ahead of
the listing of the ENI's own entries and behind the lookups, and the
bind is refused with `neighbors` where one of the two cannot be read or
they differ, as behind a rename. A name that left the ENI's device and
came back between the two gives the same index twice, so the read also
takes the host's count of device events, `/sys/kernel/uevent_seqnum`,
ahead of the first of them and behind the second, and the bind is
refused with `neighbors` where the count moved or cannot be read. The
kernel counts the events of every device there: a device that is added,
removed or renamed anywhere on the host inside those few milliseconds
refuses the bind as well: the tool refuses once and ends, and one more
run of the same command reads the neighbors afresh, while under
RB-bind-volume its step 3 escalates the line. A release
reads the host's links as the
JSON `ip -json link show` prints, ahead of its first command and
again in its route read, behind the route listings, in
a closed form: one array of objects, each device's `ifindex` an
unsigned whole number, its `ifname` a string and its `altnames`, where
it has any, an array of strings, and of the device at the ENI's index
the `link_type` and the `address` as strings; strings with the seven
escapes `ip` prints and no raw control byte, numbers in JSON's form, no
member name twice in one object, no space between values, at most seven
arrays and objects inside one another and nothing behind the array but
one newline. A listing outside that form fails the release at its
`network` step, before any command at the first listing and before any
route command at the second, with the mappings file kept; `ip`
prints a control byte of a device's name or alias raw, other than the
five it escapes, and a listing that holds one is outside it. A bind
reads the ENI's IPv4 addresses and its alternative names as the JSON
`ip -json -details -N addr show dev <name>` prints, in the same form:
one object, of the ENI's name, whose `addr_info` is an array; of each
IPv4 address in it the `label`, the `local` address, the `prefixlen`
and the `scope`, which `-N` prints as `0` for the global scope, and,
where the address has them, `metric`, `broadcast`, `noprefixroute`,
`secondary`, `dynamic` and the two lifetimes. A listing outside that
form, of another device or with no `addr_info` refuses the bind with
`ip`, and an address with another member refuses it under the words
below. The listing holds the ENI's IPv6 addresses as well, which a bind
reads from the kernel's own table. A release
whose replay failed looks the
returned ENI up again and replays from its first command, with listings
of its own, where the ENI's name changed meanwhile; under an unchanged
name, and behind the last such rerun, it fails at its `network` step
with the mappings file kept. `ip` prints the device
name an IPv4 policy rule selects by as it stands in the rule's line, so the
words behind a newline in one print on a line of their own. A bind
asks its `ip` program that prints lines, the one of the IPv4 routes and
rules, for its route
listings first and reads a
line as a route only ahead of the first line an index opens: a line
behind that one that no index opens refuses a bind with `text`. A bind
reads the host's IPv6 state as JSON, in the same form: on a host with
IPv6 one `ip -6 -json -details -N` process prints three arrays, for
`link show`, `route show table all` and `rule show`. Of each route a
bind takes `dst` as a string and `type`, `table`, `protocol` and
`scope` each as a number in a string, which `-details` prints whatever
they hold and `-N` as numbers, so that no name of a host's file stands
in them; `dev`, where the route has one, and the `dev` of each of its
`nexthops`, as the name of exactly one device of the link array, whose
interface index says whether the route is the ENI's; and `encap`, where
it has one, as an object. Of each rule it takes `priority` as a whole
number, `src` as a string, and `dst`, `iif` and `oif` as strings and
`table` as a number in a string where the rule has them; a rule names
the ENI where its `iif` or its `oif` is, whole, the ENI's name or one of
its alternative names, or its `src` or `dst` the ENI's link-local
address. The mark of a detached device is the member `iif_detached`
or `oif_detached` with `null`, as `ip` prints it, or `true`; under
another value the rule is outside its row. A bind reads the host's IPv4
rules a second time in that form, on a host with IPv6 and on one
without: one `ip -4 -json -details -N` process prints two arrays, for
`link show` and `rule show`, and a bind takes each rule of them as it
takes an IPv6 rule, but for the link-local address. The printed IPv4
rule listing stays the one a bind reads for its words: each word
behind a rule's priority is held against the ENI's name, each word of
each of its alternative names and each of its IPv4 addresses, alone or
ahead of a prefix length, and the lookup of each recorded gateway
reads the rules' lines. The two IPv4 rule listings are two processes
at two instants, and no judgment rests on their agreement. A rule of
either family whose `iif` or `oif`
carries no such mark and is the name
or an alternative name of no device of the link array of its own
process is attached to a
device whose name left it, as an alternative name that was taken off
the ENI: the kernel keeps matching it by the device's index, the
listing no longer says whose it is, and a bind refuses with `rules`
until the rule is removed or a device carries the name again. Such a
rule prints in `ip -4 rule show` or, for an IPv6 rule, in
`ip -6 rule show`, with its name and no `[detached]`, and
`ip link show <name>` finds no device. To bind an ENI on such a host,
the owner of its network configuration removes the rule and, where
the host needs it, adds it again by a name its device holds, or gives
the name back to the device the rule was made for
(`ip link property add dev <device> altname <name>`). Where that
device is the ENI to be bound, the removal alone lets its bind pass:
a rule by a name that the ENI holds names the ENI and refuses with
`rules` as well, so the rule added again by such a name, and the name
given back, each leave that bind refused. Under
RB-bind-volume the line goes to step 3's item on
`Eni(Unverifiable("rules"))`, which removes no rule and escalates. A rule
whose name another device carries by now is admitted, also where the
kernel still matches it by the ENI's index: no listing shows the
device a rule is attached to, so the owner of the host's network
configuration keeps a name that a rule selects by on its device, or
removes the rule, ahead of a bind. An output outside the form, or a device of a link array
outside its row, refuses the bind with `ip`; a route outside its row
refuses it with `routes`, and with `tables` where it lacks `table`; a
rule outside its row refuses it with `rules`. A device whose name or
alias holds a control byte that `ip` prints raw puts the link array
outside the form: it refuses each bind with `ip`
while it stands, whichever device it is and on every host, since a
bind lists every device of the host beside the IPv4 rules. For the
same reason a device, or a name of a device, that leaves the host
between two runs of that listing refuses the bind with `ip` on every
host, as the read of several runs states above; a bind made again
reads the host without it. The `ip` of iproute2
6.2.0 prints a tunnel encapsulation as the string `encap` with the
encapsulation's members among the route's own, and 6.3.0 and newer
print the object: on a host whose `ip` is 6.2.0, an IPv6 route with a
tunnel encapsulation, on whatever device, refuses each bind until the
route is gone or the host holds 6.3.0 or newer. It refuses with `ip`
where a member of the encapsulation repeats a member name of the
object it is printed into, since the form takes no name twice in one
object, as the `dst` of an `mpls`, `ip` or `ip6` encapsulation does in
a route's own object; and with `routes` where the string `encap` is the
only fault of an output inside the form, as with a `seg6local`
encapsulation of the action `End.DX6`, and with an `mpls`, `ip` or
`ip6` encapsulation in an item of `nexthops`, which holds no `dst` of
its own. An encapsulated route of the ENI itself refuses under every
`ip`, as each route of the ENI other than the kernel's own entries
does. The
three arrays share the 1 MiB a tool may print: a device's object takes
about 500 bytes of it and an IPv6 route's about 125, so about 8,000
IPv6 routes fit beside a few devices, and a host whose links, IPv6
routes and IPv6 rules print more refuses each bind with `ip`. The two
arrays of the links and the IPv4 rules share 1 MiB of their own: an
IPv4 rule's object takes about 80 bytes, so about 2,000 devices fit
beside a few rules, and a host whose links and IPv4 rules print more
refuses each bind with `ip`. A
bind reads the ENI's neighbor entries as JSON as well: it starts
`ip -4 -json -N` for each of two listings with that listing's one
command, for `neigh show proxy`, the proxy entries of every device and
of none, in two to six runs where the read succeeds, and for
`neigh show dev <name> nud all` in one run behind them. One run of
`ip -4 -json -N -force` with a `neigh get proxy <ip> dev <name>` for
each next hop follows them. A run that shows every next hop's entry
absent, and one that prints an entry for every next hop, are read as
they stand. Where a run ends with a failure and its standard error
shows not every next hop's entry absent and holds nothing else, a
failed run with no text there among them, the bind gets no entry the
run printed: a second run then asks for the first next hop not shown
absent alone, to name the refusal. That run gives `Neighbor(<ip>)`
where it prints the entry and `neighbors` otherwise, as for a not-found,
and admits nothing.
A run that was stopped, or that wrote any other text to its standard
error, refuses with `neighbors` and no second run. Each run may
print 1 MiB, the proxy listing with the proxy entries of other devices
among them and the ordinary listing with the entries of addresses no
peer routes through: about 13,600 to 15,000 reachable entries fit the
ordinary listing, fewer where entries hold more members. A proxy
listing that prints more refuses each bind of an ENI in the host's
network namespace with `neighbors`, and an ordinary listing that
prints more refuses each bind of that ENI. The run of the lookups has
room for the answers of over 16,000 next hops, more than one run of the
ordinary listing has for their entries, and a bind of more next hops
than its answers have room for is refused with `neighbors`. A
release's route read asks its `ip` program for the two route listings
alone and reads the links from a listing of their own. A bind and a release ask
`ip` for the routes of `table all`, and `ip` looks the word up among the
host's table names before it reads it as every table: where the table
names file names a table `all`, the listings hold that one table, with
no `table` word on any route. A listing of every table prints that word
on each route outside the main table, so a bind and a release take
their IPv4 route listings as of every table only where one route of
them, with no tunnel encapsulation, lists a `table`, as the local-table
routes of an address do. Where none does, and no other refusal of what
the listings hold answers first, a bind refuses with `tables`,
and a release whose mappings file holds a route fails at its `network`
step before any route command, with the mappings file kept: on a host
that names a table `all` where the check of the names files, stated
below, did not read the name, since that check refuses a table named
`all` in a file it reads ahead of every listing, and in a network
namespace whose route
listings hold no route outside the main table. A bind's `ip` program
of the IPv6 state looks the word up on its own. Under `-details` it
prints the member `table` on each route of a listing of every table and
on no route of a listing of one table, so a route without it refuses a
bind with `tables`; beside that, a
bind takes its IPv6 listing as of every table only where one route of
it stands in another table than main,
where the network namespace holds an IPv6 address, and, on a
host with IPv6, where it holds none and the kernel's own listing of its
IPv6 routes, `/proc/net/ipv6_route`, holds a route: a
line other than the one the kernel lists for the root of a table that
holds no route to `::/0`, whose
destination and source read zero at the prefix length zero, whose
metric reads `ffffffff` and whose flags read `00200200`. A reject route
to `::/0` with no source at the metric `ffffffff`, which a caller
wrote, prints that line word for word: it stands on the loopback
device, is no route of an ENI, and a bind asks nothing for it. A
namespace with no IPv6 address that
holds an IPv6 route and none outside the main table binds no ENI. In a
namespace with no IPv6 address whose kernel listing reads as root lines
alone, or as empty, and on a host without IPv6, a bind asks no route
outside the main table of its IPv6 listing; its other checks of it
stand.

On a host with IPv6 a bind reads that listing of the kernel's,
`/proc/net/ipv6_route`, on each capture that reaches this check. The
check stands behind the four `ip` programs and behind the refusals
ahead of it: a capture that ends earlier, as on a master, a stacked
device, an address table it cannot read or a second link-local
address, reads no such listing. The bind holds the ENI's IPv6 routes
against it as well as against
the listing of `ip`. The kernel's dump, which `ip` prints, can leave a
route out of every run on a host that nothing changes: it gives the
next hops of a multipath route as one record and goes on behind the
last of them, past a route of the same prefix and metric that stands
between two of them, and by a reading of the kernel's source a
multipath record that fits no reply ends the dump as complete on some
kernels. The kernel's own listing prints each route as a line of its
own. A line of it on the ENI that is none of the three entries the
kernel makes again on the returned interface refuses the bind with
`routes`: `fe80::/64` at the metric 256 beside a link-local address,
the local entry of that one address, and `ff00::/8` at the metric 256,
each with no source and no next hop. The kernel's listing prints no
table and no protocol, so a line in the shape of one of those entries
can be a route of another table, which the kernel does not make
again: a bind admits no more lines of an entry than the listing of
`ip` holds routes of it, and a line beyond them refuses with `routes`
as well. An entry of the kernel's that comes to stand between the run
of `ip` and the reading, as the local entry of a link-local address
whose duplicate detection ends there, refuses so too, and a second
bind does not meet it. Where the listing of `ip` lacks an entry of the
kernel's on every run, as behind the dump's skip above, each bind
refuses with `routes`, also where a release could replay the ENI's
state: the classes behind the refusal then show no route that explains
it, and `/proc/net/ipv6_route` holds more lines on the interface than
`ip -6 route show table all` prints routes of it. A line of another count of fields
than ten refuses with `routes`; the resolution of an ENI, which reads
the same listing for an IPv6 default route, refuses such a line with
`ipv6_route`. The two words stand apart for what each asks: the
capture asks whether a line is a route of the ENI that it admits, and
a line it cannot cut is none; the resolution asks the listing alone,
and a listing outside its form is one it cannot read. The bind takes two readings of
the listing that agree, a line's reference count apart, under still
counts of `/proc/net/rt6_stats`, all seven of them, and judges the
mounts over the listing and the counts ahead of each reading; where the
listing cannot be read, no two of six readings agree under still
counts, or a reading is larger than 64 MiB, the bind refuses with
`ipv6_route`, with a route outside the main table in the listing of
`ip` and with none. On a link whose
traffic moves a count across so many of the six readings that no two
stand still and agree, as neighbor discovery
moves the third, a bind can so be refused and is run again.

A bind that takes an ENI, and a release that restores an ENI,
first judge the host's names files of `ip`, ahead of their first
`ip` process and of any driver write, since `ip` looks a word up among
the names of its names files before it reads it as a number. They read
`rt_protos`, `rt_scopes`, `rt_realms`, `rt_dsfield` and `rt_tables` in
each of `/etc/iproute2`, `/usr/share/iproute2` and `/usr/lib/iproute2`,
with each `*.conf` file of `rt_protos.d` and `rt_tables.d` there,
whichever of them the installed `ip` reads, and take an absent file or
directory as holding no line; a link whose target is gone is no absent
entry and is refused. Each file is a regular file of at most
65,536 bytes and 1,024 entries, and a drop-in directory holds at most
64 `*.conf` files. A line is shorter than 511 bytes and holds no NUL
byte; it holds spaces and tabs alone, a comment behind `#`, or a
number, white space and a name, with optional text behind white space
and `#`. The number is decimal digits, or `0x` and hexadecimal digits,
of 0 to 255, and of 0 to 4,294,967,295 in `rt_tables`. The name spells
no number (not digits alone, not `0x` or `0X` with hexadecimal digits,
no sign ahead of either), is not `all` in `rt_tables`, stands for one
value among the files of its kind and, where `ip` has it built in for a
protocol, a scope or a table (`default`, `main` and `local`), stands
for its built-in value; and a built-in value of a protocol or a scope
stands under no other name. A host with
anything else is refused with
`Eni(Names(NamesRefusal { file: .., line: .., row: .. }))`, which names
the file, the line (0 for the file or the directory itself) and the
rule that failed, and a release keeps the mappings file. A table named
`all` in a file this check reads is refused here, ahead of every
listing; the judgment of the listings by a route that lists a `table`
stays for a name this check did not read. A release
also refuses with `Mappings(Format("eni.routes"))`, ahead of any
command and with the mappings file kept, a mappings file whose route
holds behind a word `tos` a number in another form than `0x` and
hexadecimal digits, the form in which `ip` lists one: a word that is
named in none of the `rt_dsfield` files the check judged and that is
hexadecimal digits, behind a sign and `0x` or `0X` or
neither. A release that clears the record of an earlier boot reads no
names file, starts no `ip` process and writes no driver file.

What a release reads and cannot check stays with the host and the
deployment. Each line states what a release does where it does not
hold:

- The bind tool runs in the network namespace whose devices its `/sys`
  shows. A release finds the returned ENI and its interface index
  under `/sys` and names it to `ip` by that index. In another network
  namespace than the one its `/sys` shows, the release holds the
  device at that index to the recorded MAC, as the item
  on the ENI's interface index below
  states, in the listing ahead of its first command and in the listing
  of its route
  read behind the address commands: where no device or two stand at
  the index there, or the device's `link_type` and `address` are not
  `ether` and the recorded MAC, the replay
  fails before its first command or before its first route command,
  and the release fails at its `network` step with the mappings file
  kept. An Ethernet device there that holds the index and the recorded
  MAC passes the checks of both listings: where every other
  check passes, the release sets the MTU, the link state, the
  addresses and the routes on it, and removes the mappings file where
  its commands succeed.
- From the bind to the release the deployment keeps the ENI's name and
  the word `if<N>` off every other device's name and alternative
  names: a release names the ENI by that word and tells its routes by
  the name its link listing gives the device at the index, and it finds another device under either only
  in the link listings it reads. A listing that the kernel cut with no
  word of `ip` on its standard error is read as whole, and a device it
  left out takes the release's commands.
- From the release's read of the ENI's interface index to its last
  command the ENI stays registered in its network namespace, so the
  index stays the ENI's. A rename keeps the index and fails no
  command. Where the ENI leaves and another device takes the freed
  index, the release holds the device at that index to
  the recorded MAC in the listing ahead of its first command and in the
  listing of its
  route read, and fails at its `network` step where the device is of
  another link type or holds another MAC; a device that takes the index
  behind the route read, or an Ethernet device that holds the
  recorded MAC, takes the commands that follow, and the release removes
  the mappings file where they succeed.
- No IPv4 policy rule of the host selects by a device name with a newline.
  `ip` prints the name
  as it stands in the rule's line, so the words behind the newline print on a
  line of their own. Where no index opens that line, a bind refuses with `text`.
  No alternative name of the ENI holds a line feed: a rule that selects
  by such a name prints over two lines, an index can open the second, and
  a bind beside that name refuses with `text`.
  Each alternative name of the ENI holds a word: a rule that selects by
  a name of ASCII whitespace alone, or of no byte, prints no word of it,
  so the rule's line names no name of the ENI, and a bind beside that
  name refuses with `text`.
  A rule's device name is one string of the JSON listing of either
  family, and a
  bind compares it whole: a rule whose `iif` or `oif` is a name of the
  ENI refuses with `rules`, with a newline in it or without.
  A bind reads the ENI's addresses and names, and a release the host's
  links, as JSON, in
  which a label and an alias are each one string, and a release's route
  read prints no
  rule: a newline in an alias fails neither, and a label with one
  refuses a bind with `label`, as every label other than the ENI's name
  does.
- The mappings file holds each route as a bind wrote it. A route
  another hand wrote into it, with a `table` word, or with a type of
  service behind another word than `tos` or under another name than
  `ip` lists, is outside what a release
  compares: a release holds such a route's destination, type of
  service and metric against the main table's routes, whatever table
  the route names. With a `table` word it replaces the route in that
  table where no main-table route that is not the ENI's stands under
  those three, and otherwise appends it there, or runs no command
  where the ENI's own listing holds the route in the file's words.
- The host's `ip` reads its names files from `/etc/iproute2`,
  `/usr/share/iproute2` or `/usr/lib/iproute2`, the three directories
  the check reads; the files stay as the bind and the release judged
  them while each runs; and each name a mappings file holds keeps its
  value from the bind through the release's last replay. The check
  reads the files once, and each `ip` reads its own again by itself.
  An `ip` built to read another directory reads files the check never
  judged. Where one of these does not hold, two values can share a
  printed spelling when the release compares its words: where another
  device's route stands under a recorded route's destination, type of
  service and metric, and the ENI lists a route in the recorded words
  that holds another value, the release runs no command for the
  recorded route, ends with status 0 with that route missing, and
  removes the mappings file. Otherwise, where the check of the
  recorded type of service passed, the release replays a route
  under the value its name has at
  the replay: where the
  kernel takes it, the release ends with status 0 with the route under
  another protocol, scope, realm or type of service than the bind
  found, and removes the mappings file; where the name stands for no
  value by then, or the kernel refuses the route under its value, the
  replay fails at its `network` step on every run, with the mappings
  file kept.

So a deployment that binds an ENI holds these for the bind tool: the
network namespace whose devices its `/sys` shows; the ENI's name and the word `if<N>`
reserved against other devices' names and alternative names, and the
ENI's interface index kept through a release; IPv4 rule device
names with no newline and alternative names of the ENI that each hold
a word and no line feed; an `ip` that reads its names files from the three
directories the tool judges, names
files that stay as the tool judged them, with each recorded name at
its value through the release; one device
lock directory, `/run/kestrike-bind`, that every bind of an ENI, every
release and every rollback of the host reaches, so that all share its
entry `route-step.lock`; and
mappings files that the
bind tool alone writes. The host gate that admits a host to serve
establishes none of them.

A bind of a volume checks the volume twice, and each check reads the
process table three times: once for open descriptors and, before and
after that, for files registered with io_uring instances. Each of the
second check's three readings answers only behind a quiet window: one
further pass over the process table and the 100 ms behind it, through
which the host has started no process or thread. A reading waits for
such a window through 300 windows, so it can wait 30 seconds, with the
time of its 300 passes on top, and the three readings together three
times that: a bind of a volume on a host that keeps starting tasks can
run more than 90 seconds before it answers. It holds its owner lock
through both checks and their waits, and its device locks and its
record through the second check alone. A check also reads
the host's count of device events ahead of its three readings and
behind them. The tool makes the whole check again from its first
reading where no reading found the volume in use and one of three
causes ended the check: that count moved between its two readings of
the loop devices (`loops`), or every listing of the process table that
a reading of the rings or of the open descriptors allows found a new
process (the two `listing` labels below). A check is made four times in
all at the most, whatever mix of the three causes ended its tries, and
the bind is then refused under the cause of the fourth. Ahead of a
check made again behind a listing the tool waits 10 seconds, and behind
a moved count it waits none. It reads its clock behind that wait, and
where the wait ended ahead of its 10 seconds the bind is refused under
the listing's label with no further check. A check that waits longer leaves such an
event more time to fall inside it, and a bind whose checks are made
again holds its owner lock for each of them and for each wait, and its
device locks and its record for those of its second check. Behind the
bind, ahead of a refusal's line and beside a `bound`
line, the tool prints `identity: asked again what=<cause> count=<n>` on
standard error, once for each check it made again, with the cause that
ended the check before it, where `<n>` counts them through the run;
the exit status is the bind's. From ahead of its first check a bind or
a release ignores a hangup, `SIGINT` and `SIGTERM`, so it ends by its
own outcome, also behind a lost session, and a kill alone ends it
sooner.
A reading that has no answer refuses the bind before any driver write,
and the tool prints `identity: unverifiable what=<label>` with the
label of the reading's cause. The list of labels is closed, and of a
check's three readings the first that has no answer names the label,
but for a listing: a check whose reading ended on one makes its other
readings, and a use they find or another label of theirs is its answer.
A match of the volume that the reading itself made, in a round it
finished ahead of the listing, is a use as well, and the check ends as
`in-use` with no check made again.
Ahead of the first
reading each check tests the tool's capability and user namespace,
and a tool without them prints the capability's label, whatever a
reading would meet. The
reading of open descriptors: `processes-moving`, the host started a
task in every window; `processes-listing`, every listing of the process
table the reading allows found a new process or followed a fall of the
last task ID; `processes-threads` and `processes-descriptors`, a
process's threads or a table's descriptors changed through every
listing the reading allows of them; `processes-capability`, the tool
lacks `CAP_SYS_PTRACE` or runs outside the initial user namespace, or
`/proc` does not show which; `processes-walker`, a thread of the
reading failed to start or panicked; `processes-unread`, any other read
failed, or the host refused the tool the wait behind a pass or
interrupted it eight times in a row with no fall of the span left. A
reading of the rings: `rings-moving`, as for the
descriptors; `rings-listing`, every listing of the process table the
reading allows found a new process; `rings-threads`, no two listings
of a process's threads agreed within the reading's bound;
`rings-reads`, a ring showed no whole listing of its registered files
at every read; `rings-passes`, a task's descriptors showed a sign of a
moved ring in every pass, a number that vanished, rings at other
numbers, or a ring whose `fdinfo` entry was missing while its
descriptor stood; `rings-unread`, any other failed or malformed read,
a slot of a ring's table that the kernel prints as a root, `/` or
`/\040(deleted)` and no more, which shows no name to tell the volume
by, or a wait behind a pass that failed as for the descriptors.
Either reading: `processes-covered`, a mount covers an entry of `/proc`
that the readings judge, or the tool cannot tell where `/proc` stands
among the mounts. Under a `moving`, `listing` or `threads`
label, run the bind again once the starts have stopped.

Behind the second check the kernel counts the open files of the
namespace's block device and of its partitions. The bind sets the
device's soft block size to another size than a first open sets,
through its exclusive claim, closes the claim, opens it again and reads
the size: the kernel sets the size at an open that finds no open file
and at no other. Where an open file stood from the bind's set of the
size to that open, in any process and whether a descriptor, a ring, a
socket's queue or a mapping holds it, and no other process set the
size meanwhile, the bind asks the kernel to set the size it found
again and refuses with `Identity(OpenFile("<namespace>"))` before any
driver write, whether or not that set succeeds, and prints that the
kernel counts an open file the check's readings did not show. Where
that set fails, the device keeps the bind's size until an open that
finds no open file sets the kernel's first-open size.
Each set that changes the size makes the kernel write the device's
dirty pages back and then drop its page cache, and a store that a
process holding the namespace open makes through a mapping between the
two is lost with no error, so the refusal can cost that process a
store. The size's
set takes `CAP_SYS_ADMIN`; without it the bind refuses with
`identity: unverifiable what=canary`. A process that opens the namespace
afresh during the bind's last calls is not counted, nor is an open file
beside which another process sets the device's block size between the
bind's two claims, and the count reads neither of the namespace's two
character devices. So nothing may start on the volume, or set its
block size, while a bind of it runs. Where the count reads another
logical block size or another size of the namespace than the second
check resolved, the bind refuses with `Changed` before any driver
write. That comparison stands behind a count that ended: a count that
refuses answers its own refusal. A size that grows behind the count's
read is recorded as the count read it, and an attach under that record
refuses it.

From ahead of the second check's last resolution a bind holds the
directory of the controller's PCI function open, and from ahead of the
ENI's second check the directory of the ENI's function. It writes each
function's driver override through its directory, so the write
reaches the function that was resolved or fails with
`override failed`. Behind a device's `bind` step, and once more ahead
of its return, the bind refuses with `Changed` unless the device's
address still names that directory. The rollback of a bind writes to a
device only while its address names that directory: it compares ahead
of each write, and its `unbind` and `bind` writes behind a comparison
that held go by the address. Where the address
names another function or none, the rollback writes nothing there, the
bind answers `Unrestored` with `Changed` as its second code, and the
record stays for a release. Behind its write of the override and behind
its write of the unbind the bind compares the same way and refuses with
`Changed`, so a function that took the address ahead of either
comparison gets no `unbind` and no `bind` write. One limit stands. A
driver's `unbind` and `bind` files take an address, so a function that
takes a device's address between a comparison and the write behind it,
two calls that follow each other, and that the device's kernel driver
holds by then, loses that driver to the bind's unbind. The bind then
answers `Changed` ahead of its `bind` write. Its rollback writes nothing
to that function, which stays off its kernel driver until it is bound
again.

A bind of an ENI takes the host's route-step lock, the entry
`route-step.lock` of the device lock directory `/run/kestrike-bind`,
ahead of its second check of the ENI and holds it to the end of the
ENI's move to `vfio-pci`; a bind of a volume alone takes no such lock.
It waits for each holder ahead of it, another owner's release, rollback
or bind of an ENI, for 180 seconds at the most, prints nothing while it
waits and keeps its owner lock, its device locks and its record that
long. A bind that cannot take that lock, or that has waited for it for
180 seconds, fails at its `network` step ahead of that check: its line
names `the route-step lock in <directory>` ahead of the error and
prints the ENI's driver as the tool read it then. The bind has made no
driver write for the ENI. It returns a controller that it had moved to
`nvme`, and a bind without `--earlier-boot` then removes the record.
Where the controller's return fails,
the bind answers `Unrestored` and keeps the record. Where the record's
removal fails, the bind prints that failure at its `mappings` step in
the lock's place, and a bind that had moved a controller prints the
lock's refusal behind it on that line. The same holds behind every
other refusal of a bind that had moved a device and returned it: a
removal that fails is printed as `mappings failed`, with the bind's
refusal behind it. The record stays where its
unlink failed, and the next bind in the directory without
`--earlier-boot` then refuses with `AlreadyBound`; it is gone where the
removal failed behind the unlink.
A bind with `--earlier-boot` removes no record there: it writes a
record of the earlier boot in the place of its own, and where that
write fails it prints `mappings failed`, whether or not it had moved a
controller, as stated below for a bind behind a reboot.

A bind admits the ENI's network state only inside the domain release
restores: its MTU, link state, global IPv4 addresses and main-table IPv4
routes. A bind refuses an ENI that is a port of a bond, bridge or VRF
with `master`, and one that another device is stacked on with `upper`.
An IPv4 address of the ENI refuses the bind with `label` under a label
other than the ENI's name, as `ens6:1` is, with `scope` at a scope other
than `global` or inside 127.0.0.0/8, with `peer` where it names a peer,
with `deprecated` where it is deprecated, and with `addresses` where
its object in the address listing holds a member outside those named
above, as `tentative` or `protocol`, or one of them in another type or
range, as a prefix length above 32; an IPv6 address of the ENI
other than one link-local address refuses it with `ipv6`. The address
listing is a bind's second view of the ENI's IPv6 addresses, behind the
kernel's own table, `/proc/net/if_inet6`: an IPv6 address in it that
the table did not give, as one that arrived between the two reads,
refuses with `ipv6` as well, whatever its state, tentative or
deprecated among them, and an IPv6 object of the listing outside its
form, as one with a peer's address, refuses with `addresses`. On a link that
is up, an IPv4 address of the ENI that is the broadcast address of
another of its addresses, that address's `brd` or the last address of its
prefix, refuses the bind with `broadcast`. The kernel's local table holds
the broadcast entry and the address's own entry in the order in which the
two addresses were assigned, and a lookup returns the first; the address
listing shows no such order, and a release assigns the addresses as
listed, so it could leave the other entry first. The refusal comes at
the bind's first check, ahead of the record and of every driver write,
and the cause names `ip -4 addr show dev <device>`. Where the address
arrives between the bind's two checks, the second check refuses the same
way, with no driver write for the ENI, and a bind that names a volume as
well returns its controller as stated for `Changed` below. To bind such
an ENI, the owner of its addresses takes off the interface the address
whose `brd`, or whose prefix's last address, is the other address, and
assigns it again with the `brd` and the prefix length it is meant to
have; under RB-bind-volume the line goes to step 3's item on
`Eni(Unverifiable("<what>"))` with any other word, which sets no address
and escalates. The removal of an address can remove the other addresses of
its prefix and the routes through it, and an address that stood under a
broadcast entry has no route of its prefix, so the owner compares the
interface's addresses and routes with those it is meant to have ahead of
the bind. A route of the
ENI in a table other
than main, apart from the kernel's local-table entries of its addresses,
refuses the bind with `routes`. So does a main-table route of the ENI
unless release replays it as the same route. A bind reads the ENI's
IPv4 routes in two listings of one read, the listing by device and the
listing of every table, each printed by an `ip` process of its own, and refuses with `routes` a route that the second
names under the ENI and the first does not hold in the same words, apart
from the kernel's own entries of the ENI's addresses. It runs those
listings
again until two runs in a row print the same listings and hold each
line a run before them printed, so a route
added while it reads makes it read again, two runs that agree and lack
a route that a run before them printed, as a route that leaves between
two runs is, do not settle the read, which refuses the bind with `ip`
where no two later runs agree and hold that route inside the six, a
route that left ahead of every
run's listing of it refuses nothing, and a route that the two
runs that agree show in the second listing and not in the first
refuses the bind with `routes`; a bind started again reads both
afresh. A bind reads the IPv6 routes in one listing of every table,
which one `ip` run prints as JSON behind the host's links and ahead of
the host's IPv6 rules. It runs that `ip` again as well, until two runs
that count, with no run that counts between them, print the same links,
routes and rules, element for element,
and hold each element a run before them printed, of a run that does
not count as well. Two such runs may
differ in the number of a route's `expires`, in the flags `linkdown`
and `dead` of a route and of its next hops, in the digits of a
number with a sign, a fraction or an exponent, or one past 64 bits,
in a link's member `linkinfo`, the details of its driver, whose counts
and timers move with traffic and with the clock, and in nothing else. A link
whose state changes while the bind reads, as a carrier that arrives
does, makes it read once more; two runs that agree and lack a link
that a run before them listed, a name that such a run listed for a
link, its `ifname` or one of its alternative names, or such a route or rule, do not settle
the read, which refuses the bind with `ip` where no two later runs
agree and hold it inside the six. A
route of either family added behind the listings leaves with the device, and a
release does not restore it. Where the ENI carries a
main-table IPv4 route to the destination 0.0.0.0, as its default route
is, or an IPv6 default route, the bind
refuses with `Eni(Management)` where it resolves the ENI, since such an
ENI manages the host. Release replays a unicast
or multicast route whose every word is its destination, a `via` gateway
or one of these attributes: `proto`, `scope` as `host`, `link`, `global`,
`site` or a number below 255, `src`, `metric`, `tos`, `onlink`, a
numeric `realm` of at most 65535, a numeric `realms` pair with each side
at most 255,
`mtu`, `advmss`, `window`, `ssthresh`, `cwnd`, `initcwnd`, `initrwnd`,
`reordering`, `hoplimit` and `congctl`, each with an optional `lock`,
`quickack` and `fastopen_no_cookie` of 0 or 1, and `features` of one
feature. A bind refuses a route whose destination holds a bit below its
prefix length, one whose prefix length, `metric`, numeric `scope`,
`realm`, side of `realms` or numeric metric stands in another form than
decimal digits with no leading zero, one at scope `nowhere` or 255, one
whose `realm` is above 65535, and one whose `hoplimit` is above 255,
`mtu` above 65520 or `advmss` above 65495: a release would write another
route for it, or none. `ip` prints the route state flags `linkdown` and `dead` where a
word may stand; a bind reads past each, and a release writes the route
without them. A route with any other word refuses, for example a tunnel
encapsulation, an `rtt`, `rttvar` or `rto_min` metric, an offload or trap
flag, a nexthop object, or a realm or scope under a name the host gave
it. A route with no listed scope refuses unless it is a unicast route
through a gateway, and so does a `default` route through an IPv6
gateway. The ENI's routes refuse together when two share one
destination, type of service and metric, and when a route's gateway is
neither one of the ENI's addresses nor inside a prefix route the kernel
adds with an address or a link-scope or host-scope route that release
replays first; a route with `onlink` needs neither, and its IPv4 gateway
must be no address of the ENI, no broadcast address of one, and no
address whose entry of the local table in the capture's route listing,
under the longest prefix that holds it, is a `local`, `broadcast`,
`anycast` or `multicast` entry of another interface, an entry of those
four types that lists no table counted with that table's, each of
which the kernel refuses at the release; an
address that another interface takes behind the capture refuses the
release's replay all the same; an IPv6 gateway
must be link-local or `onlink`, on an ENI whose MTU is at least 1280 and
a host whose `net.ipv6.conf.default.disable_ipv6` is 0. The capture
holds an IPv6 gateway against no address of the host: the kernel
refuses, with `Gateway can not be a local address.`, a link-local
gateway that is the ENI's own address and any other gateway that an
interface of the host holds as its own, and a release whose replay
meets that keeps the record and leaves the ENI on its kernel driver
without that route and each route that the replay orders behind it. A
route line of an IPv4 listing with whitespace outside ASCII refuses. An address has no
line of its own: a label that holds such whitespace is a label other
than the ENI's name and refuses with `label`.
The routes of the host's other devices, and its `blackhole`,
`unreachable`, `prohibit`, `throw`, `nat` and `xresolve` routes, which
belong to no device, do not refuse the bind, with these exceptions: a
main-table one that shares a destination, type of service and metric
with a route of the ENI, or the destination and metric when it has a
tunnel encapsulation, beside which release could restore the ENI's
route only behind it, in an order the record does not hold; a main-table one
whose `src` is one of the ENI's addresses, which the kernel removes with
the address, and one with a tunnel encapsulation and such a `src` in
whatever table it lists, since the encapsulation's words can hold a
`table` of their own; a multipath one with a next hop on the ENI; and one through
a nexthop object, unless `ip` lists another device for the object, which
it does for none when `net.ipv4.nexthop_compat_mode` is 0. A route whose
tunnel encapsulation names a program, behind `in`, `out`, `xmit` or
`endpoint`, lists the program's annotation as it stands in a printed
line, with its
spaces and its newlines, and no word behind the program's name can be
told from the route's own. A bind therefore refuses with `routes` where
the host holds such an IPv4 route, of any type and on any
device, and a release, which reads the host's IPv4 routes, fails at its
`network` step with the mappings file kept where it holds one:
a host that holds an IPv4 route with a program binds no ENI and
releases none until that route
is gone. In the IPv6 listing, which a bind reads as JSON, a program's
annotation is one string inside the route's `encap` object and takes no
word of the route: an IPv6 route of another device with a program
refuses no bind where `ip` prints that object. In the IPv4 listings,
which they read as printed lines, a bind and a release take the word behind `link_dev`, `oif`,
`iif`, `vrftable` and `lookup` of a tunnel encapsulation as the name of
a device or a table, whatever it spells, and the name behind a word of an
encapsulation outside these five and the four that name a program, as
one that a later release of iproute2 adds, by its spelling, as a word of
the route. iproute2 also prints a
table's name or number behind the `table` word of a `seg6local` encapsulation,
which a bind and a release read as the route's own `table` word; a route
with a tunnel encapsulation shows no listing of every table, whatever
`table` it lists. Two
interfaces in one subnet hold prefix routes under one destination, so
give the ENI's addresses a `metric` of their own. Any other IPv6 route
of the ENI than its default route and the kernel's own entries, those
of its link-local address and the local table's `multicast ff00::/8`,
which an ENI whose link is up and ready with IPv6 enabled holds with no
IPv6 address as well, also
refuses with `routes`. Where the IPv6 listing is
that of a table named `all` and leaves that route out, the bind
refuses with `tables` where the listing holds a route, which then
lacks its `table`, and with `routes` where it is empty, since the
kernel's own listing holds the route on the ENI; an IPv4 rule of which a
word behind its priority is the ENI's name, a word of one of its
altnames or one of its addresses, a table's or a protocol's name among
those words, refuses with `rules`, and so does a rule of either family
whose `iif`
or `oif` is, whole, the ENI's name or one of its altnames, an IPv6
rule whose
`src` or `dst` is its link-local address, a rule of either family of
the host that
is attached to a name no device of the link listing of its own `ip`
process holds,
and a rule of a JSON rule listing outside its
row of the form. Behind the first line of `Eni(Management)`, `routes` and `rules`
a bind prints three classes of the ENI's entries as the `ip` listings of
that run read them: its default routes of the main table; its routes
of another table, without the kernel's own entries of its
addresses; and the rules that name it, an IPv4 rule by a word behind
its priority, as its line prints, a rule of either family by its
`iif` or `oif` and an IPv6 rule by its `src` or `dst`, as
stated above, each by its members, with each rule of either family
attached to a name that no listed
device holds; an IPv4 rule whose printed line is listed stands there
once, as that line, and one that its JSON listing alone shows stands
by its members. Of two IPv4 rules at one priority that print the same
source, destination, `iif` and `oif`, the class can show one alone,
as its line; a bind behind that rule's removal shows the other. The class of rules can list a rule of the kernel's own:
a word of one of the ENI's altnames that such a rule holds names the
ENI there, as `main` of the altname `up main` stands in
`32766: from all lookup main`, and a bind refuses with `rules` while
that altname stands. No row of a class is taken from the kernel's own route
listing: where a line of it caused the `routes`, the classes print
what the `ip` listings hold of the ENI, which can be nothing. Which
IPv6 routes of those listings are the kernel's own entries, and so in
no class, is decided with the link-local address that the kernel's
address table gave. An IPv4 route, and an IPv4 rule that the class
lists as its printed line, prints as the words of that line; an IPv6
entry, and an IPv4 rule that its JSON listing alone shows, prints as
compact words of the members of its
object in the JSON listing, in their order, each name followed by its
value where the words hold one, as
`priority 32765 src all iif ens6 table 7 protocol 3` for a rule. The
words of a rule printed so do not say its family: `ip -4 rule show`
and `ip -6 rule show` tell which of the two holds it. A
member that holds `null`, as `not` of a rule, or a number of which
the form reads no value, one with a sign, a fraction or an exponent or
past 64 bits, prints as its name alone, and a member that holds an
empty array or object, as `flags` of a route with no flag, is left
out. The elements of an array and the members of an object print in
their order, and a string prints without its quotes, so the words do
not give back the object. A network service that configures the
ENI writes such entries. The classes do not choose the refusal: an IPv6
default route refuses with `Eni(Management)` in whatever table it
lists. A class prints its entries, at most eight with the count of the
rest, and `and the rest unread` behind them where the run read it in
part; `none` where the run read it whole and found no entry; and
`unread` where it found none and did not read it whole. The act is the
escalation, which RB-bind-volume step 3 states for a bind of an `ebs`
volume: a bind takes the ENI only while no class holds an entry. A
network service that configures every `ena` device, as
`amazon-ec2-net-utils` does on Amazon Linux 2023, writes such entries
and writes them again when the ENI returns to `ena` at a release, until
the deployment takes the ENI out of that service, as RB-bind-volume
states. Where all three classes read `none`, the listings of
that run held no entry of them, and the act is the same escalation.

Release replays the recorded MTU, link state, addresses and main-table
routes. Between the addresses and the routes it reads the host's IPv4
routes, since a route may have come to stand under the destination, type
of service and metric of a recorded route after the bind, as the prefix
route of a second interface in the ENI's subnet does once that interface
holds an address at the ENI's metric. The kernel refuses `ip route
replace` of the ENI's route there with `File exists` when the ENI holds
the route already behind the other route, changes nothing when the
ENI's route stands first, and otherwise writes the replace over the
first route there. So release runs no command for such a recorded route
that the ENI's own listing already holds, appends one that it does not
hold behind the other route, and replaces every other recorded route. It
tells the ENI's routes in the host's listing by the name the link
listing of that same read gives the device at the ENI's index, and writes over no route it read as
another device's. From ahead of that read to behind its last route
command a release holds one host-wide lock, the entry `route-step.lock`
of the device lock directory `/run/kestrike-bind`, and so does the
rollback of a failed bind: a release waits there while another owner's
release or rollback reads and writes its routes, for one route read and
the route commands behind it, and then reads the routes that owner
wrote. A bind of an ENI holds that lock as well, from ahead of its last
read of the ENI's network state to the end of the ENI's move to
`vfio-pci`, so that no release and no rollback of another owner writes
a route in between: the ENI's leave takes its addresses off the host,
and where no other interface of the host holds an address the kernel
removes with it each main-table route whose `src` is that address, on
whatever device it stands. A release waits there for such a bind as
well, for the reads of that check and the three driver writes of the
move, which the tool does not bound. Behind the ENI's leave the kernel
refuses a recorded route whose `src` is an address that left the host
so, and the release fails at its `network` step with the mappings file
kept. A release waits for each holder ahead of
it in turn, for 180 seconds at
the most in each replay of its network state, prints nothing while it
waits and keeps its owner lock and its
device locks that long; a release or a bind that is stopped and has not
ended
keeps the lock, and while it does each other owner's release that
restores an ENI waits its
180 seconds and then fails its `network` step with the mappings file
kept, and each other owner's bind of an ENI fails that step with its
ENI unmoved. So the
route commands of two owners released at once write over no route the
other's wrote, where both reach that same entry: a
release whose `/run/kestrike-bind` is another directory than the other
owner's shares no lock with it. The `ip` that writes a release's routes
holds the lock as well, until it exits, also where its release is
killed while it writes or gives that `ip` up unreaped: no other owner's
release reads the routes while that `ip` can still write, and an `ip`
that does not exit keeps the lock. A release that cannot take that lock,
as where the device lock directory no longer passes its checks or the
entry has a second name, or that has waited for it for 180 seconds,
fails at its `network` step
behind its addresses and before its route read, with the mappings file
kept, and its line names `the route-step lock in <directory>` ahead of
the error; where the return of a controller of the same record failed
as well, the release prints that failure in its place, with the
mappings file kept. What it can still write over, or fail on: a route
gained between that read and a route's command, the prefix route that
the kernel derives from an address another owner's release puts back
ahead of its own hold of the lock among them (that owner's release
appends it again where its record holds that route, and no command
puts it back where its record holds none); a route that stood
through the read while every run of it left the route out, as each
listing of a route table that changes while it is listed can (no one change of the table hides a
route from both of the two runs that agree, and two runs that agree
are no snapshot of the table); and the route of a
device whose routes `ip` printed under a name that the ENI holds once
the links are listed, behind the routes of that same read. Where
another device holds the word `if<N>` the read names the ENI by only
while the ENI's own routes are listed, that device's routes read as the
ENI's own, and a recorded route among them gets no command. A name that
two devices of the link listing carry, a route with a
tunnel encapsulation and a
recorded type of service each read toward the other device:
release then appends, or runs no command, where a replace was due.
Where the ENI itself holds a route
under such a recorded route's destination, type of service and metric
in other words than the record's, as a prefix route changed after its
address made it, release appends the recorded route and the ENI keeps
both; where the kernel takes the two for one route, as under a flag the
record does not hold or a protocol the host has named since the bind,
it refuses the append and the release fails at its
`network` step. A rerun behind a failed release chooses its commands
from its own read: where a route the read does not take for the ENI's,
a device-less one included, still stands under a
recorded route's destination, type of service and metric, it runs no
command for a recorded route that the ENI's listing holds in the
recorded words, as one appended before, and appends one that it does
not hold; where no such route stands there, it replaces the
recorded route. The kernel refuses that replace where the ENI holds the
recorded route already behind another of its routes under that
destination, type of service and metric, as an earlier run's append
leaves it, until that other route of the ENI is removed; otherwise the
replace writes over the first route there or changes nothing. A read
that fails, a line of
either route listing that release cannot read, a link listing behind
them outside the closed form, with no device or two at an index or with
another device under the word `if<N>`, or a device at
the ENI's index that is no Ethernet device with
the recorded MAC, fails the
release at its
`network` step before any route command, with the mappings file kept;
run the release again, behind the change of the host's state where the
failure names one. The read is two reads of `ip`, the route listings
and the link listing. The route listings, each an `ip` process of its
own under no `-batch`, are run at least twice and six
times at the most, until two runs in a row agree and hold each line a
run before them printed, and those runs share
one bound of 30 seconds; the link listing is one run of at most 30
seconds. Each listing prints at most
1 MiB of output, the bound of every tool the bind
starts: a
host whose IPv4 routes, or whose links, print more fails the release
on every run. A failed bind
restores the ENI's network state the same way.
The kernel derives the returned ENI's other entries from those
addresses and the host's IPv6 settings at release: the prefix route of
the first address of each network and prefix length unless that address
has `noprefixroute` or the network lies in 0.0.0.0/8, the local table's
entries, and the IPv6 link-local address with its routes. A link-local
address assigned
by hand, or a derived route deleted before the bind, is replaced by the
kernel's own. Release replays an address's `noprefixroute`, which keeps
the kernel from adding that address's prefix route. The returned ENI
starts from `net.ipv6.conf.default.disable_ipv6`, and the kernel takes
a route through an IPv6 gateway only while that setting is 0, so keep it
0 until release.

The bind removes the ENI's device with the rest of its state: link
attributes such as `alias`, `group` and `qlen`, altnames, nexthop
objects that name the device, neighbor entries, queueing disciplines and
device sysctls. The returned ENI starts from the kernel's defaults for
that state, so apply it again after release. The capture supports Linux
5.14 and later: an earlier kernel's `broadcast` entry for a prefix's
network address refuses the bind with `routes`.

Arguments are read as OS strings. `--wc-manifest`, `--state-dir` and
`--other-state-dir` take any path the OS can name, its bytes passed
through unchanged; option names and the `--volume`, `--record`, `--kind`,
`--serial`, `--eni` and `--peer` values must be UTF-8 and match their
grammar, which for `--record` is stated below: a
`vol-` or `vol` volume ID (with `--serial`, followed by 1 to 17
lowercase hexadecimal digits), `ebs`, `nvme` or `hdd`, 1 to 20 characters
from `!` to `~` other than `=`, an `eni-` ENI ID, an IPv4 peer. `--kind`
and `--serial` each need `--volume`. Where no `--help` or `-h`
takes effect first, a missing, conflicting, unknown or
malformed argument, a non-UTF-8 textual one, a single-valued option
given twice, a bind without `--wc-manifest`, or a `--move-kept` with no
`--state-dir` or with an option of a bind or a release, exits 2 with the
usage line before the privilege check, the PID-namespace check or any
file, kernel or metadata effect. The exit status tells the kinds of end
apart:

| Status | Kind | Ends |
| --- | --- | --- |
| 0 | go | A bind or a release that completes, a release with neither `--volume` nor `--record` that finds no `mappings`, at its read under the owner lock or, in a directory that holds no `bind.lock`, at its lookup of the record's name, where it takes no lock, which prints `nothing to release: the state directory "<directory>" holds no mappings record` on standard output, `--help` that prints the help text, `format-set` that prints its set, and `--version` that prints the answer of a build that recorded its revision. |
| 1 | stop | Every refusal and failure the other rows leave. No caller starts the command again on this status: the printed line names the check or the repair. `AlreadyBound` is among them, for a record of the running boot and of an earlier one alike, since the bind reports it before it reads the record, and so is a release that a held lock refuses. |
| 2 | usage | A request the parser refuses, with the usage line. A valid `format-set` that did not print a complete set also exits 2. This is not a usage error; its diagnostic, if any, is its own, never the usage line. |
| 75 | again | A bind that `Lock(Kind(WouldBlock))` or `Lock(Custom { kind: WouldBlock, error: DirectoryLockRefusal })` refuses, where another holder has a lock the tool takes, and `instance metadata: <error>` where the connection for the token request timed out, was refused, found the host or the network unreachable or found the network down. The refusal comes ahead of every record and driver write, and the same command may pass later. At a bind with `--earlier-boot`, also `identity: not-found`, `identity: namespaces count=0`, `identity: unverifiable what=rings-listing` and `identity: unverifiable what=processes-listing`, which a bind without the word ends at status 1: the run made no driver write and no count of the namespace's open files, the record of the earlier boot stands behind it byte for byte, and the same command may pass later, as for a volume whose controller or namespace appears behind the run. At that bind also `Eni(Metadata("<path>", <cause>))` where `<cause>` is `NoAnswer(..)`, `Status(500)` or `Status(503)`: the run made no driver write and no count, and the record of the earlier boot stands byte for byte. At that bind also `instance metadata: <error>` of an error of those three classes: the run ends ahead of every lock and of every read of the record, so it shows nothing of a record. At that bind also `Eni(NextHop(<ip>))`, where the bind's rounds of solicitation gave no hardware address for that next hop: the run made no driver write and no count, and the record of the earlier boot stands byte for byte. At that bind also `mappings failed: <error>` and `Lock(<error>)` where the error is of no room, of a quota or of a read-only file system: the run made no driver write, and behind `mappings failed` at this status the record of the earlier boot stands byte for byte. Where the command names a volume that is never attached, each run ends so, and a unit that starts again on this status runs its bounded starts and ends failed. Status 75 is necessary for a new start and does not permit one by itself: a caller waits between starts, bounds them, and makes the reads that RB-bind-volume's item for the line states. |

A `--move-kept` run ends at 0, 1 or 3, as stated below. Its status 1
behind `Lock(Kind(WouldBlock))` is the one status 1 that is run again,
once the lock's holder has ended.

Each line that names the state directory, an entry on the way to it, its
mappings record or an `--other-state-dir` prints the name's bytes with
each byte outside printable ASCII escaped, as `\xc2\xa0` for a
non-breaking space, and with a backslash ahead of a quote, an apostrophe
and a backslash. The lines `owner lock: kept the staging entry` and
`owner lock: removed the staging entry` print their directory so as
well. A remedy line writes a release command
with a directory's name where that name is printable ASCII, and names
the command's own arguments for every other name.

The tool writes its last lines through a helper thread and gives each
stream two seconds. Where that thread cannot start, as at a limit of
tasks, the tool writes the lines itself through a write that returns
where the stream has no room: sends that do not wait on a socket, an
open of its own that does not wait on a pipe or a terminal, and the
stream's own descriptor on a regular file. A stream of another kind then
takes no line, and a line that finds no room within the two seconds is
cut there. The two seconds and that fallback are this writer's alone:
`format-set` writes its set directly to standard output, with no such
bound, and its one line on standard error is the best effort its own
paragraph states.

A failed driver step, or a recorded address that changed, also prints the
device's actual state. Each refusal keeps its exit status whether or not
standard error takes its line, and a bind or release that completes exits
0 whether or not standard output takes its `bound` or `released` line, or
the line of a release that skipped a controller that left or cleared the
record of an earlier boot.
Where standard output loses the `bound` line, the state directory's
mappings file holds the mappings that line prints: the bind writes it
before its first driver write and keeps it once the bind completes. A
bind run under a file size limit below its mappings record's size, with
`SIGXFSZ` at its default action and unblocked on the thread that runs
the bind, ends by that signal at its `mappings` step, before any driver
write, and leaves no `mappings.tmp` in the state directory: the record's
bytes go to a file with no name, which takes that name only once they
are whole and synced; with the signal
blocked or ignored, the write fails and the bind exits 1 at that step.

A refusal's first line on standard error names its code, as
`kestrike-bind: Wc(Kernel)` does. Behind the first line of a refusal that
the command or a file it names caused, the tool prints two lines more:
`kestrike-bind: cause:` with the condition that failed, or the set of
conditions the code stands for where the refusal carries no fact that tells
them apart, and `kestrike-bind: remedy:` with the act that answers it,
naming the option, file or module to correct. These refusals carry the two
lines: `choose one action`, whose two lines stand behind its usage line
and, as that line does, ahead of the privilege check; a state directory, or
an entry on the way to it,
that another user owns or can write, whose owner reads as the overflow user
ID, that stands on a file system type outside the tool's list, that a call
could not examine, whose error the cause repeats, whose path does not
resolve, or that is no directory; a release whose state directory does
not stand and a bind whose state directory has no directory above it; an
`--other-state-dir` that stands on a file system type outside the tool's
list or whose file system type could not be read, that its group or other
users can write, or whose owner reads as the overflow user ID; a mappings
record, the tool's own at a release and at a bind with `--earlier-boot`
or that of an `--other-state-dir`, that another user than root and its
state directory's owner owns or that its group or other users can write
(`Mappings(Io(..))` whose error holds `Unruled` with the record's path,
its owner and its mode); a
manifest
that is absent, a symbolic link or behind more links than the kernel
follows, a directory, a FIFO, a socket or a device, below an entry that is no
directory or named with a trailing separator, opened with a device, an inode
or a mount ID that the tool could not read, denied permission at its
open, file system type read, `fstat` or read, not UTF-8, longer than
1,048,576 bytes, owned by another
user than root or writable by others, or whose line the parser refuses,
while another error of its open, file system type read, `fstat` or read
prints the failed call and its error as the cause and a manifest on a file
system type outside the list prints `Manifest("file system")` alone;
a module file that is absent or unreadable, owned by
another user than root or writable by others; `Wc(Kernel)`,
`Wc(Interface(..))`, `Wc(Module(..))` and `Wc(Loaded(..))`; `Posture`;
`Lock(Kind(WouldBlock))`; at a bind with `--earlier-boot` that ends at
status 75, `mappings failed` and any other `Lock(<error>)`, whose cause
names the file that found no room or a read-only file system;
`Request` for more
than 65535 peers and for a peer that names no single station;
`AlreadyBound`; `OtherOwner`; an absent record or `--other-state-dir`
(`Mappings(Io(..))` of kind `NotFound`) and an `--other-state-dir` that is
no directory (`Mappings(Format("state directory"))`); a record of a
format this build does not read (`Mappings(Version)`, and
`Mappings(OtherVersion { record: <n>, build: <m> })` where the record's
one `format` line names the format `<n>` and this build writes
the format `<m>`), at a release, at a
bind with `--earlier-boot` and, for the record of an `--other-state-dir`,
at every bind; a record of
another instance or of another boot at a release and at a bind with
`--earlier-boot` (`Mappings(Instance)`, `Mappings(Boot)`);
`EarlierRecord(..)`; a record of another volume than a release's
`--volume` names, or of none (`OtherVolume`); at a release with
`--record`, a record of another identity (`OtherIdentity`) and a device
that is not shown to be the recorded one (`Unidentified`); the identity
codes
`not-found`, `duplicate`, `serial-stated`, `serial-missing` and
`inotify-instance`, and
`kind-model` and `kind-pci` with the model or pair they read; and
`Eni(NotFound)`, `Eni(Primary)`, `Eni(NextHop(..))`, `Eni(Management)`,
`Eni(Attribute("local-ipv4s"))`
and `Eni(Unverifiable(..))`, the last with the condition its word stands
for and, for a word of the ENI's addresses, its master or its upper
devices, the listing that shows it, and for `version` at a bind also
with the error of the tool's read of `ip -V`. Every other
refusal prints its first line alone. The exit status is the code's with
the two lines or without them, and, as for the first line, whether or not
standard error takes each of them. A remedy names no removal of a record
by hand, of a route or of a rule, and no
change of an entry another user could have written: it names another
`--state-dir`, a file the approving deployment installs again, the
release of a binding that its owner has confirmed, the release that
clears the record of an earlier boot, or the escalation
that leaves the record in place. A remedy that gives a release command
names `--other-state-dir` for each other owner's state directory beside
the binding's own `--state-dir`: a release reads another owner's records
only in the directories its command names.

Each line the tool starts on standard error opens with `kestrike-bind: `.
A first line prints a path, an argument or another program's error text
as it stands, so a text that holds a line feed runs onto a further line
with no such start. Ahead of a bind or a release the tool prints these
lines:

- `<slip>; give --wc-manifest <file> ...`, the usage line, with exit 2,
  which ends `; --help prints the usage and requirements`.
  `<slip>` is `unknown argument <text>`, `<option> needs a value`,
  `<option> needs UTF-8`, `<option> needs` with the grammar of its value,
  `<option> needs a path` for an empty value of `--wc-manifest` or of
  `--state-dir`,
  `<option> given twice`, `choose one action`,
  `--kind and --serial need --volume`,
  `--volume with --serial needs vol or vol- followed by 1 to 17 lowercase hexadecimal digits`,
  `--wc-manifest is required`,
  `--earlier-boot takes no --help and no --version`
  or `format-set takes no argument`.
- `the help text: <error>`: standard output refused the help text.
- `the version text: <error>`: standard output refused the answer to
  `--version` or `-V`; exit 1.
- `this build recorded no source revision: its build command gave no KESTRIKE_SOURCE_REVISION`:
  the answer to `--version` or `-V` of a build that recorded none, behind
  the answer's lines on standard output; exit 1.
- `must run as root`: the effective user is another than root.
- `must run in the host's PID namespace`, and
  `cannot identify the PID namespace: <error>` where `/proc/self/ns/pid`
  cannot be read: the bind's check of the processes lists every holder of
  a device only in the host's PID namespace.
- `<path> must be root's or the owner's, writable by them alone, on a local file system type`:
  the state directory, or an entry on the way to it, failed its check. A
  state directory the tool could not create prints the error of its
  creation. An `--other-state-dir` on a file system type outside the
  tool's list, one that its group or other users can write and one whose
  owner reads as the overflow user ID print the line with that directory
  as `<path>`, behind the state directory's own check and its locks.
- `the state directory "<directory>" does not stand, and a release makes none`:
  a release reads the state directory it is given and creates neither it
  nor a directory above it. The line prints the directory's bytes with
  each byte outside printable ASCII escaped, as `\xc2\xa0` for a
  non-breaking space, and with a backslash ahead of a quote, an apostrophe
  and a backslash, between quotes that show a blank at its end.
- `the directory "<parent>" above the state directory "<directory>" does not stand, and a bind makes the state directory alone`:
  a bind makes the state directory with mode 0700 where it is absent and
  the directory above it stands, and makes no directory above it.
- `<path>: <error>`: a call could not examine the state directory or an
  entry on the way to it, and the line holds that call's error: the lookup
  of a level, the open of an entry, the read of its file system type or of
  its metadata, or the read of the path's canonical form, of the current
  directory or of a link's target. Only a lookup that answers
  `No such file or directory` reads as a level to create; a lookup that
  answers another error refuses the level ahead of every creation. The
  line also stands for an `--other-state-dir` whose file system type
  could not be read, with that directory as `<path>`.
- `write-combining manifest <file>: Manifest("<what>")`: the manifest
  could not be opened or read (`file`), stands on a file system type
  outside the list above (`file system`), grants its group or other users
  write permission (`mode`), has another owner than root (`owner`), holds
  a line with no `=` (`line`) or a key other than the four (`key`), holds
  a `kernel`, `config_sha256` or `patch` line that is absent, repeated,
  empty or holds a `=`, or holds a `module=` line the parser refuses
  (`module`).
- `<file> must be root-owned and writable by root only`: a module file
  the manifest lists is absent or unreadable, has another owner than
  root, or grants its group or other users write permission.
- `instance metadata: <error>`: a bind of an ENI could not open its
  session with the instance metadata service; exit 75 where the
  connection for the token request timed out, was refused, found the
  host or the network unreachable or found the network down, and exit 1
  for every other error. A bind with `--earlier-boot` exits 75 as well
  for an error of the classes `NoAnswer(..)`, `Status(500)` and
  `Status(503)`, which the item on `Eni(<code>)` below states.

Behind a bind or a release that took the state directory's lock, the tool
prints `owner lock: <report>` on standard error, once for each staging
entry the lock kept, as
`kept the staging entry "<name>" in <state-dir>: <cause>; see RB-bind-volume step 3`,
once for each staging entry the lock removed, as
`removed the staging entry "<name>" in <state-dir>: a file of user <uid> with one name, empty`,
or with `<n> bytes that its record's proof accepts` in the place of
`empty`, and once for a failure of its sweep, as
`the staging sweep listed no entry: <error>`. The lines stand ahead of a
refusal's line and also beside a `bound` or `released` line or the line
of a release that skipped a controller that left or cleared the record
of an earlier boot, and the exit
status is the bind's or the release's with them or without.
RB-bind-volume step 3 routes the line of a kept entry, which names the
step unless its cause is that the mount of the entry or of its directory
could not be read: that line ends at its cause. The line of a failed
sweep names no entry and no step. The line of a removed entry reports a
removal that is made and names no step.

`--move-kept --state-dir <dir>` moves each entry at a staging name of the
state directory, and of its `soak-store`, to a name that ends in `.legacy`
in the same directory. It binds and releases nothing, reads no device and
no driver file, writes no record and keeps every entry in its directory.
It runs as root or as the directory's owner, in any PID namespace, and
takes `--state-dir` alone. A staging name is the name of a record with
`.tmp` behind it, or another spelling of that name: another ASCII case,
periods behind it, or bytes outside ASCII in or behind `.tmp`; an entry
that its directory resolves a staging name to by a further rule of
equal names, and lists under a spelling outside these, stays outside the
run's listing as it stays outside every staging sweep's. The records
are `mappings`, `authority`, `authority-refused-<digest>`,
`authority-unconfirmed-<digest>`, `ready`, `end`, `host.key` and
`assignment` in the state directory, and `shard-<n>`, `replacement-<n>`,
`standbys-<n>`, `volume-<id>`, `page-<n>-<n>`, `label` and `watermark` in
`soak-store`. The run takes every entry at such a name, an entry that the
lock's sweep removes among them, so a record that an earlier build
published under such a name stays, under its new name. One entry stays
for a sweep: a staged `watermark` of the store's user with one name whose
bytes the store's own sweep proves whole. That sweep removes it at the
store's next open, once it has written the log beside it back and synced
that log, and a rename does neither. For it the run prints
`left the staging entry "watermark.tmp" in "<directory>" for the store's next open, whose sweep writes the log beside it back and removes the entry`
on standard output, opens that log for reading alone, and counts no move.

The run holds the state directory's path to the rule a bind holds it to,
with the directory's owner in the place of root, and takes the directory's
lock on the `bind.lock` that stands. It makes no lock file: a directory
with no `bind.lock` is one whose lock no process has taken, and the run
refuses it. Where a bind, a release, a client, a soak or an owner holds
the lock, the run refuses with `Lock(Kind(WouldBlock))`, as a second bind
does, and moves nothing. Where `soak-store` is a directory, the run holds
it to the state directory's mount and owner and to a mode that gives its
group and other users nothing, and takes that directory's lock as well,
which refuses with the same code while a store holds it. Behind the lock
it holds the path to the rule once more, and to the directory the lock
holds. It holds its locks until its last sync has
returned, so no process that takes the lock runs between the run's first
read of the directory and that sync. The lock excludes a process that
takes it on the same `bind.lock`: nothing may remove or replace
`bind.lock` or the state directory while the run lasts.

Under the lock the run lists both directories and pins each entry at a
staging name without following a link. Through the pin it reads the
entry's type, user, count of names, size, device and inode and, for a
regular file of at most 16 MiB, its SHA-256. Once every entry is pinned,
it renames each inside its directory, by a rename that replaces no entry,
to `<name>.legacy` or to the first of `<name>.2.legacy` through
`<name>.99.legacy` that links nothing, and reads that the new name links
the pinned file and the staging name links nothing. Behind each rename it
prints one line on standard output:

```text
moved the staging entry "<name>" to "<new name>" in "<directory>": <type>, user <uid>, names <count>, bytes <size>, device <number>, inode <number>, sha256 <hex>
```

Both names print as a kept line prints a name: inside
quotation marks, with a byte outside UTF-8 as `\x` and two hexadecimal
digits and a control character as its escape. The directory prints
inside quotation marks with its bytes escaped as the lines of a bind and
of a release escape a state directory's: `\t`, `\r` and `\n` for a tab, a
carriage return and a line feed, a backslash ahead of a quote, an
apostrophe and a backslash, and `\x` with two hexadecimal digits for
every other byte outside printable ASCII. The line of the path rule
shows its path so escaped, with no marks. `<type>` is `regular file`,
also for an empty one, `directory`, `symbolic link`, `FIFO`, `socket`,
`block device` or `character device`. The line holds no `sha256` for an
entry that is no regular file, and `sha256 unread (<why>)` for a regular
file that is longer or that the run could not read. Behind the last rename
the run syncs each directory, also where it moved nothing, so that a
rename which an earlier run made and did not sync stands across a power
cut. The run ends in one of three ways:

- Exit 0, with the last line `move-kept: <count> moved; "<dir>" synced`
  on standard output: every entry at a staging name is moved aside, a
  whole staged `watermark` apart, and each directory is synced. `<count>`
  is 0 where the run renamed none.
- Exit 1, with the last line `move-kept: refused, nothing moved` on
  standard error: the run renamed nothing. The lines ahead of it name
  each cause: the line of the path rule, the lock's code with a line that
  says who acts, a failed listing, a store directory that fails its
  checks, or
  `left the staging entry "<name>" in "<directory>": <cause>; <act>` for
  each entry the run did not take. `<cause>` is `its open failed`, as
  where the entry stands on another mount than its directory,
  `its read failed`, `its rename to "<new name>" failed`, each with the
  error, `its name links another file than the one pinned`, as for an
  entry that a process outside the lock replaced,
  `each name from "<first>" to "<last>" links an entry`, for a staged
  `watermark` `its judgment failed`, with the error,
  `it holds marks, and the store holds neither a watermark nor a shard record, so the store's next open would start a new watermark`,
  the same behind `it stands at mode <mode>, so its marks go unread` for a
  stage at another mode than 0600,
  or `a staged watermark of user <uid>, which the store's sweep judges as that user`,
  or
  `a symbolic link at a name where a soak's receipt check follows a link, under a .legacy name as well`:
  each name of `soak-store`, and each name of the state directory that
  opens with `authority-refused-` or `authority-unconfirmed-`, in any
  ASCII case and past bytes outside ASCII. A line
  `the symbolic link "<link>" in "<directory>" leads to the staging entry "<name>" in "<directory>", and a move of that entry leaves the link with no target`
  stands for a symbolic link of the state directory or of its
  `soak-store` that resolves at the run's read and reaches, on its way,
  an entry the run would move; a line
  `the read of the entry "<name>" in "<directory>" ahead of the first rename failed`
  stands for a link whose way the run could not read.
- Exit 3, with the last line
  `move-kept: stopped after <count> renames with its directory syncs incomplete`
  on standard error: the run renamed that many entries and did not reach
  the end of its syncs. The line ahead names the step: a `left` line for
  a later entry, `renamed the staging entry "<name>" to "<new name>" in
  "<directory>", and the read behind the rename did not confirm it`, or
  `the sync of "<directory>" failed`. Each of them goes to escalation: a
  later run that ends at exit 0 moves what still stands at a staging name
  and shows nothing of the renames this run made.

A run that a signal or a power cut ended is run again: an entry it had
renamed stands under its `.legacy` name, or behind a power cut under its
staging name again, and the second run syncs the directories in the first
case and moves the entry in the second.

The lines that send an operator to `--move-kept` each name the entry's
directory. A bind and a release print the kept line behind `owner lock:`.
`kestrike-soak` prints it behind `kestrike-soak: owner lock:` for an entry
of the state directory, and behind `kestrike-soak: soak store:` and
`kestrike-soak: soak watermark:` for an entry of the state directory's
`soak-store`; it ends at exit 2 behind the watermark's line, and behind
`kestrike-soak: soak store: Unknown: <file>: <error>` where the entry
holds the staging name of a record the run creates. `kestrike-client` prints it behind
`kestrike-client: the state directory:` for `ready.tmp` and `end.tmp` of
its `--state` directory and ends at exit 1, and behind
`kestrike-client: the mappings' directory:` for an entry of the directory
of its `--mappings` file. A lab build's `init` names the
host key's or the assignment's staging name in a line that holds
`the staging name of`. For each of them `--state-dir` is the absolute
path of the state directory of the command that printed the line, taken
from that command's own arguments and working directory and never from
the printed line, which shows a control character and a byte outside
UTF-8 as escapes: the `--state-dir` of a bind or a release,
`/run/kestrike` where it gave none; the directory of the mappings file
that a soak's `KESTRIKE_MAPPINGS` names; the `--state` of a client, or
the directory of its `--mappings` file for a line behind
`kestrike-client: the mappings' directory:`; and
the `state` of a lab configuration.

A regular file of the binary's user with one name is what a record write
leaves where a power cut ended it under an earlier build. An entry of
another type, of another user or of more names is one that no write of
these programs leaves. A name that ends in `.legacy` is no staging name:
no staging sweep removes an entry under one, and no record write refuses
over one. The move frees the staging name and shows nothing of a later
run: a `kestrike-soak` run's receipt check and a lab build's `reset` read
an entry under a `.legacy` name by their own rules. The receipt check
refuses a `KESTRIKE_SOAK_RECEIPT` whose last name is a `.legacy` name
that the move gives a staging entry of these directories, or that is
another name of the file under such a name, as it refuses a staging
name and ahead of the write that empties a receipt. Its line,
`KESTRIKE_SOAK_RECEIPT names the <name> record: kestrike-bind --move-kept keeps a staging entry under that name; give the receipt at "<path>" another path`,
names the receipt's path and the act. A run refuses over a symbolic link
of these two directories that leads to an entry it would move, as the
lines of exit 1 state, since the receipt check refuses over a link it
follows to no target; a link elsewhere than in the two directories is
outside that read and dangles behind the move. `reset` removes each
regular file of `soak-store`, and each regular file of the state
directory whose name opens with `authority-refused-` or
`authority-unconfirmed-`, a `.legacy` file among them, and removes
nothing where such an entry is no regular file. It lists `soak-store` by
each name's bytes, so it takes a `.legacy` name that keeps a byte outside
UTF-8.

The first line of a bind or a release that refused or failed names one of
these codes. Behind the code of `Lock(<error>)` and of
`Mappings(Io(<error>))` the line carries a colon and the error's own
text, as in `Lock(Kind(WouldBlock)): operation would block`:

- `Lock(<error>)`: the state directory's lock or a device's lock was not
  taken. `Lock(Kind(WouldBlock))` stands for a bind, a release or an owner
  that holds it, with exit 75 at a bind and exit 1 at a release, and its
  cause names the state directory's lock file,
  `bind.lock`, with the commands that keep that lock until their process
  exits: a bind or a release of the directory, a `kestrike-client` started
  with its mappings file and a `kestrike-soak` run. Its remedy leaves
  `bind.lock` in place. It names a further bind only once a holder that
  is a bind or a release of the directory has ended, and the escalation
  behind any other holder and for a refused release.
  `Lock(Custom { kind: WouldBlock, error: DirectoryLockRefusal })` stands
  for another holder of the lock that a bind, a release and a client
  place on the state directory itself behind the file's, with exit 75 at
  a bind and exit 1 at a release. Any other error
  stands for a check, a read or a create
  that failed on the way to the lock. An error that carries a text
  names the check in it, as a lock directory of another owner does. A
  bare kind or operating system error names none on the first line:
  `Lock(Kind(PermissionDenied))` stands, among others, for a device lock
  directory that its group or other users can reach.
- `OtherOwner { bdf: .., state_dir: .. }`: the mappings file of that
  `--other-state-dir` holds the device of this command at that address.
  A record of the running boot of this instance holds the device at each
  address it names. A record of an earlier boot of this instance, where
  its boot ID and the host's have the kernel's form, holds against a
  bind the device that carries each serial or ENI ID it names, wherever
  that device stands, and a bind that names another serial and another
  ENI ID passes at an address it names. A release passes such a record
  where it names the release's own serial or ENI ID. Where it names an
  address of the release for another device, one release is held to
  that address: a release of a record of the running boot and of
  format 4, which states no mark, that does
  not hold what stands there to its own record. It holds a function on
  `vfio-pci`, a function whose `driver_override` names `vfio-pci`, as a
  bind that was killed between its driver writes leaves it, a controller
  on `nvme` that the host shows under the recorded volume's serial, and
  a function on `ena`, where it restores only under the recorded MAC;
  and with `--volume` and `--detached` it writes nothing at the
  controller's address. It refuses at an empty address, for a function
  under another override on no driver or on any other driver, and for a
  controller on `nvme` that the host does not show under that serial. A
  release of a record of format 5 holds each device by the record's
  mark: it writes at an address only where the function shows that
  mark, so no record of an earlier boot refuses it. Where the function
  that such a record's bind moved has left its address, as stated under
  the release below, the release takes no device lock of that address
  and asks no other owner's record about it, of the running boot or of
  an earlier one, so it passes while another owner serves there. A
  release that clears a record of an earlier boot passes each record of
  an earlier boot, and refuses for a record of the running boot only
  where that record names its own serial or ENI ID at its own address:
  it passes one that names its address for another device. Every
  other record, as one of another instance, holds the device at each
  address it names. The `cause:` line names the record, its boot and
  what it names, and the `remedy:` line names what opens the way. Where
  a directory of `--other-state-dir` holds a record and the host's
  instance ID or boot ID cannot be read, the refusal is `Host`.
- `RecordChanged { state_dir: .. }`: a lookup of that
  `--other-state-dir`'s record found an entry, and its read found none.
- `AlreadyBound: a mappings record exists in "<state-dir>"; the requested bind of volume "<volume>" was not performed`,
  with no words on a volume where the bind names an ENI alone.
- `Request`: an ENI bind names more than 65,535 peers, or a peer that
  names no single station, as stated above for `--peer`. The cause names
  the count where the peers number more than 65,535, and otherwise each
  such peer once, in the order of its first place in the command, at
  most eight of them with the count of the rest. A bind that names
  no device, or an ENI with no peer, is refused first, by the usage line
  `choose one action`.
- `Wc(Kernel)`, `Wc(Interface("<symbol>"))`, `Wc(Module("<name>"))` and
  `Wc(Loaded("<name>"))`: a check of the kernel, its configuration or the
  approved modules, as stated above. A `proc` at `/proc` that is mounted
  with `subset=` counts as a cover of every entry below `/proc`, of an
  entry that a shell there can read as well, so a bind or a release under
  it ends at the first of its checks that reads below `/proc`. Whatever
  message that check prints, the last field of the `proc` record in
  `/proc/thread-self/mountinfo` names the option: know the cause by the
  mount table and not by the message. The cure is a `proc` mounted
  without the option, which under systemd is a unit without
  `ProcSubset=pid`. The ends named here were read in the tool's code,
  and the list is not whole: another start can end at another check that
  reads below `/proc` first. Where the `proc` shows no `sys`, a bind and
  a release end at the state directory's check, with the name
  `/proc/sys/kernel/overflowuid` and the error of its open. Where a
  mount of its `sys` directory still shows that directory, a bind with
  `--owner-file` ends with a line that opens `owners:` where `meminfo`
  does not read; behind it, a state directory that holds the mark of a
  boot, of this one or of another, or an entry that a removal set
  aside, ends a bind and a release with `Marked`, since the boot ID
  does not read; any other bind ends with `Wc(Kernel)`, and a bind with
  `--earlier-boot` and a release of a record end with `Host`.
- `identity: <code>`, with what the check read. `not-found`,
  `kind-model`, `kind-pci`, `serial-stated` and `serial-missing` are
  stated above. `duplicate`: more than one controller reports the serial
  looked up. `namespaces count=<n>`: the controller holds no namespace
  or more than one. `attribute name=<name>`: the controller's `device`,
  `namespace`, `nsid`, `queue/logical_block_size`, `serial` or `size`, or
  its PCI function's `driver_override`, is missing or malformed.
  `in-use device=<name>`: the namespace or a partition of it is mounted,
  swapped on, held or open. `unverifiable what=<label>`: a check of the
  volume's identity or use had no answer, and `<label>` names the
  reading.
  `inotify-instance bound=fs.inotify.max_user_instances error=<error>`:
  the kernel granted the check no inotify instance, which it watches its
  configfs readings with, and `<error>` is the kernel's.
  `Too many open files` stands for that setting, the bound the kernel
  holds on the instances of one user across all of that user's processes,
  and for this process's own descriptor limit; a further bind is the act
  once instances are free. `Too many open files in system` and
  `Cannot allocate memory` are states of the host, and the act is the
  escalation. The refusal comes ahead of any driver write.
  `substituted namespace=<name>`: the device
  the bind's claim opened is another than the namespace's sysfs entry
  names. A kernel count of an open file prints
  `Identity(OpenFile("<namespace>"))` with its words.
- `Eni(<code>)`. `Management` is stated above. `NotFound`: the instance
  metadata lists no interface of that ID, no network device of this
  host carries its MAC, or the ENI's PCI function is gone from its
  address ahead of the ENI's second check. `Primary`: the ENI is the instance's primary
  interface. `NextHop(<ip>)`: the bind's rounds of solicitation gave no
  hardware address for that next hop toward a peer, and the bind refuses
  the whole list of peers for it; exit 75 at a bind with
  `--earlier-boot` and exit 1 without. The line does not show that the
  network was silent: a solicitation that the host could not send ends
  the same way. The bind can have flushed and refreshed neighbor entries
  of the ENI.
  `Metadata("<path>", <cause>)`: the request to the instance metadata
  service for that path failed. `<cause>` is `NoAnswer(<error>)` where the
  tool's connection, write or read failed or ran out of time, an error of
  the host ahead of any byte sent among them; `Status(<code>)` where the
  service gave that status in the form the tool takes; and
  `NotUnderstood(<error>)` for every other end, as for a connection that
  the service closed with no byte sent or a status outside that form.
  `api/token` stands for a new session:
  ahead of its first driver write a bind of an ENI asks the service for
  one where its session would end within 300 seconds, and a request
  that fails refuses the bind with no device moved.
  `MetadataRecheck("<path>", <cause>)`: such a request failed in the
  bind's second check of the ENI. A bind that names a volume as well has
  moved the controller by then and returns it, so this refusal exits 1
  whatever its cause. Where that return fails the line reads
  `Unrestored`, and where the write or the removal of the record behind
  it fails, `mappings failed`. `Duplicate`: more than one interface of
  the metadata, or more than one network device, matches the ENI.
  `Attribute("<name>")`: the metadata's `mac`, `device-number`,
  `network-card`, `local-ipv4s` or `subnet-ipv4-cidr-block`, or the
  device's `addr_assign_type`, `device` or `driver_override`, is missing
  or malformed. `local-ipv4s` also stands for a metadata address that is
  not the interface's one address inside its subnet or that the device
  does not carry, and for one inside its subnet that names no single
  station: the unspecified address `0.0.0.0`, a loopback address
  (127.0.0.0/8), a multicast address (224.0.0.0/4) or the limited
  broadcast address `255.255.255.255`. `addr_assign_type` also stands for
  a MAC that is not the device's permanent one.
  `NotEna`: the device is off the `ena` driver, or its PCI ID is none the
  driver supports. `Unverifiable("<what>")`: the ENI's network state
  could not be read or lies outside what a release restores; `<what>`
  names the part, as `routes`, `rules`, `text` and `tables` do above.
  `neighbors` stands for the neighbor listings, for the device they are
  held to and for the lookups of the next hops' proxy entries, as stated
  above. The bind takes one sentence for the kernel's answer that a proxy
  entry is absent, `Error: Proxy neighbour entry not found.`, which `ip`
  prints from the kernel's own message. Under a kernel that words that
  message otherwise, or with an `ip` that prints no message of the
  kernel, as one built without libmnl, no next hop is shown absent, so
  no bind that resolves a next hop of an ENI in the host's network
  namespace completes: it is refused with `neighbors`, or with
  `Neighbor(<ip>)` where a listing or a lookup shows a proxy entry. The
  command
  `ip -4 neigh get proxy 192.0.2.1 dev lo`, given to the `ip` the bind
  starts, shows it: it changes nothing, and must print that sentence
  alone, on its standard error, unless a proxy entry of that address
  stands.
  `Neighbor(<ip>)`: the kernel's neighbor entry for that next hop is one
  the bind refuses and leaves in place, or a proxy entry for the hop
  stands on the ENI's device or on no device; `ip -4 neigh show proxy`
  lists the proxy entries of every device and of none, and
  `ip -4 neigh get proxy <ip> dev <name>`, with the name of the ENI's
  device, prints such an entry also where that listing lacks it.
  `Limit("<what>")`: the metadata
  lists more interfaces than the bind reads (`listing`), or its requests
  ended past their bound (`deadline`). `Names(<refusal>)`: the host's
  names files of `ip` are outside the form stated above.
- `Changed`: at a bind, as the second code of `Unrestored`, the
  rollback left a device where it stood. Its address names another
  function than the one the bind held, or none, and the rollback wrote
  nothing there; or the device stands on a third driver, its driver
  could not be read, or another hand bound it behind the rollback's
  unbind, and there the rollback first writes the recorded override
  back where the device still carries the bind's. At a bind, the
  request named another controller, or the same controller with another
  block size or size of its namespace, once a
  check of the volume's use had passed, in either of the bind's two
  checks; the device is off its kernel driver; the controller, its
  driver or its override differs between the two checks; the count
  behind the second check read another logical block size or another
  size of the namespace than that check resolved; a device's
  address named another function behind the bind's driver writes, or
  ahead of the bind's return, than the one its second check resolved;
  the ENI's network device did not stand on the function that the
  bind's first check of the ENI opened, by its name, its MAC or its
  `device` link: the bind wrote no record and no driver file, and one
  more run of the same command resolves the ENI afresh, while under
  RB-bind-volume its step 3 escalates the line;
  or the ENI,
  its driver, its driver override or its network configuration differs
  from its first check. The network configuration is the ENI's MTU, its
  link state, its addresses in listed order and its routes in any order:
  a release assigns the addresses in the recorded order, and the kernel
  takes each prefix's primary and a route's source from that order. So an
  address that changes its place among the ENI's addresses between the
  two checks, with every address and route kept, refuses the bind with
  `Changed` and no driver write for the ENI. A bind that names a volume
  as well has moved the controller by then and returns it to `nvme`, and
  answers `Unrestored` with the record kept where that return fails, as
  stated above for the route-step lock. Such a change of place costs one
  refused bind and one more run of the same command, which reads the new
  order in both checks unless the refused bind's record stayed; under
  RB-bind-volume, follow its step 3, which escalates that line.
  At a release, the device sits on a driver that a release does not
  unbind, its driver could not be read, or another hand bound it again
  behind the release's unbind, to `vfio-pci` or to any driver but its
  recorded one; or a recorded device's address names another function
  than the one the release opened ahead of its checks of that device,
  or none,
  behind those checks or ahead of a driver write, and the release makes
  no further driver write for that device.
- `Posture` and `Group`: stated above.
- `Host`: the host's instance ID or boot ID could not be read.
- `Mappings(<code>)`. `Io(<error>)`: the record, or another owner's state
  directory or record, could not be read. `Format("<field>")`: a field of
  a record is missing, repeated, unknown or malformed, or a record names
  no device. `Format` also stands for a well-formed value that the read
  refuses, and names its field: `eni.ipv4` for an ENI address outside
  the subnet that `eni.cidr` records, for one that names no single
  station, as `local-ipv4s` states above, and for one that the saved
  addresses of `eni.addresses` lack; `eni.mac` for a MAC that is all
  zeros or a group address, the broadcast address among them; and
  `eni.next_hops` for a next hop under such a MAC and for a second MAC
  under one hop address, which is a peer's own address inside the ENI's
  subnet and the subnet's router for every peer outside it; and `eni.bdf`
  for an ENI at the PCI address of the record's controller. So the tool
  can refuse a record of its own `format` that an earlier build
  admitted, as the paragraph on installing another build states below.
  `Instance`: a record of another instance. `Version`: a
  record that holds no `format` line of a format this build reads and
  names no one other format; its remedy names no release.
  `OtherVersion { record: <n>, build: <m> }`: a record that holds no
  `format` line of a format this build reads and one `format` line whose
  value is the number `<n>`, from 1 to 4294967295 in digits alone with a
  nonzero first digit, where this build writes the format `<m>`; its
  cause names the record's format and the formats this build reads and
  writes, and its remedy clears no release and no bind
  and names step 9 of RB-wave, in which the build that wrote the record
  releases it; at a release and at a bind with `--earlier-boot` the
  remedy says that this build did not write the record and that the
  step withholds a host whose installed build is not the writer:
  release nothing, install nothing and escalate with the output and a
  listing of the state directory; at a bind with no `--earlier-boot`, where the record is
  another owner's, the remedy withholds the host and escalates, since
  that step crosses one state directory; a release that names a volume
  with `--volume`, or its record's identity with `--record`, is sent to
  the escalation, since this build could not compare either with the
  record whose format it refused, and its remedy names no build and no
  step.
  `Boot`, at a release and at a
  bind with `--earlier-boot`: a record of an earlier boot of this
  instance that the command kept, as stated below.
- `NotRecorded(<device>)`: at a release, a recorded address fails the
  release's device check. The check reads the PCI IDs at the address,
  which for a controller are the record's and stand in a row of the
  identity table for the recorded kind, and for an ENI are a supported
  ENA pair, and the driver, which is `vfio-pci`, the recorded one or
  none. A driver link that the release could not read fails the check
  as well, and the printed `<device>` is a read made behind the refusal,
  so it can show the recorded driver and admitted PCI IDs for a device
  that the release refused. At a release with `--detached`, the
  recorded controller's address fails the check whatever the two reads
  show, as stated below. Over a record of format 5, a function that
  shows no mark fails the check as well. The refusal does not show that a device stands at the address:
  an address whose PCI function is gone fails the check as well, and a
  release passes over a recorded address where it certifies that the
  function left, as stated below.
- `EarlierRecord(<unmet>)`: at a bind with `--earlier-boot`, the record
  is none the option binds over, and it stays in place. `ThisBoot`: the
  record holds this boot's ID. `Devices`: the record names other devices
  than the command.
- `OtherVolume { expected: .., recorded: .. }`: at a release with
  `--volume`, the record names another volume than the one the command
  named, or none, as stated below.
- `OtherIdentity { expected: .., recorded: .. }`: at a release with
  `--record`, the record is one of another identity than the command
  named, as stated below. Both are printed by the record's keys, the
  recorded one as the record holds it.
- `Unidentified(<device>)`: at a release with `--record`, a recorded
  device is not shown to be the one that the record names, as stated
  below. The cause says what the release read in the place of the
  identity: a recorded serial that is not the one of the record's own
  volume; the address that the look for the controller of the recorded
  volume gave, where it is another than the recorded one; why that look
  ended; another serial on the PCI function that the release holds open;
  no serial of a controller on that function, whose file could not be
  read or whose class name led to another function; or a device read on
  `vfio-pci` or on no driver under a record that states no mark for it.
  The release refuses the last again for as long as the device stands so
  under that record.
- `Unmarked { bdf: .. }`: at a bind, the tool read no inode number of
  the function's directory at `/sys/bus/pci/devices/<address>`, the mark
  that the record states for each device. The bind wrote no record and
  no driver file.
- `Exchanged { bdf: .. }`: at a bind, the address showed another mark
  than the bind recorded, or none, behind the bind's second check or
  behind its move: the bind could not confirm that the function it
  checked still stands at the address. A mark that differs shows
  another function there, and a mark that could not be read shows
  neither. The bind restored each device it moved, and no
  record of this boot stands; for a bind with `--earlier-boot` a record
  of the earlier boot stands in its place. Where the removal of the
  record fails, the bind prints `mappings failed` with this refusal
  behind it, as stated above.
- `Marked: <refusal>`: at a bind, with `--earlier-boot` or without, and
  at a release, with `--detached` or without, the state directory holds
  the mark of the boot, the entry `cell-unstopped`, or an entry that a
  removal set aside at `cell-unstopped.<pid>.aside`, and that entry
  holds this boot's ID or does not read as the mark of another boot.
  `<refusal>` is the line that an owner's start prints for the entry.
  The command reads the mark under the state directory's lock, ahead of
  the record and of every device: it took no device lock and wrote no
  driver file, no network state and no record, and the entry stands as
  it stood. An entry that holds this boot's ID says that the owner or the
  soak of this directory ended in this boot with no stop of its devices
  proven, as a killed one does, and its devices can still write its
  memory: reboot the host, then bind with `--earlier-boot`. Inside that boot
  release no device of the directory, bind none and remove no such
  entry. The mark of another boot bars neither command, and neither
  removes it. Under a `proc` mounted with `subset=` whose `sys`
  directory still shows, the boot ID does not read, so the mark of any
  boot and an entry set aside each end the command with this code, and
  the line asks for a reboot: a reboot does not cure that while the unit
  or the boot sets the option again, and a `proc` mounted without the
  option does. `--move-kept` reads no mark: it moves no device.
- `Root(<rule>) { state_dir: .. }`: at a bind, the state directory, its
  record or the command breaks a rule of a drive that several owners
  share, as stated below under the root of a shared drive. `<rule>` is
  `DriveAlone`, `FunctionAlone`, `Inside` or `Above`, and the line names the
  directory that breaks it. The bind wrote no driver file and no record.
  It took no device lock, but for `Above` and for an `Inside` at a bind
  with `--earlier-boot`, which can stand behind the locks.
- `Network(<device>)`: at a release, no single network device with the
  recorded MAC was found on the recorded ENI. The release answers it at
  one of two places, and the line does not say which. Ahead of every
  VFIO group guard and driver write, for an ENI that already stands on
  its recorded driver: the release then wrote no driver file and ran no
  network command that writes. Or behind the release's driver restores,
  at the restore of the ENI's network state: the restores made until
  then stand, and the ENI's network state is not restored in full. The
  record stays in both cases.
- `Unrestored((<first>, <second>))`: a bind failed with the first code,
  and the restore of the devices it had moved failed with the second; the
  record stays for a release.
- `VfioInUse`: the kernel refuses the VFIO group file of a recorded device
  with `EBUSY`, as it does while a process holds that file or a device of
  the group.
- `VfioGroup("<step>")`: the guard on a recorded device's VFIO group
  could not be verified, at its `group`, `node` or `status` step.
- `<step> failed: <error>; device now <device>` and
  `<step> did not take effect; device now <device>`: a driver or record
  step failed, of `override`, `unbind`, `bind`, `restore`, `mappings` and
  `network`; `restore` is the read of the driver and override behind a
  device's return to its recorded driver.
  `<device>` is the device's address, driver and override as the tool
  read them behind the step.

A bind without `--earlier-boot` refuses with `AlreadyBound` wherever an
entry other than a symbolic
link stands at `<state-dir>/mappings`, and reads neither its contents nor
the boot that wrote it. A state directory on a file system that a reboot
clears, as a tmpfs is, loses its record with the reboot. A state
directory on persistent storage keeps the record through a reboot: the
record then names a bind of an earlier boot, and a bind without
`--earlier-boot` in that directory refuses with `AlreadyBound`.

A release of a state directory that holds no mappings record restores
nothing. Where the directory holds no `bind.lock` and no entry at
`<state-dir>/mappings`, by two lookups of which the lock file's is the
first, a release with neither `--volume` nor `--record` takes no lock,
sweeps no staging entry
and makes no file, a `bind.lock` among them. Every other release takes the state
directory's lock and reads the
record under it. Where that read finds no entry at `<state-dir>/mappings`,
and the lookup of that name under the same lock finds none, or where the
two lookups found neither entry, a release with neither `--volume` nor
`--record` prints
`nothing to release: the state directory "<directory>" holds no mappings record`
on standard output and exits 0, with the directory's bytes outside
printable ASCII escaped between the quotes. The line shows that the
directory recorded no binding at that read. It shows no taken lock and no
sweep of staging entries: the release that takes no lock prints the same
line. It shows no device's driver:
a device that a bind of another state directory moved stays where that
bind left it. A link or any other entry at the record's name is refused
with its `Mappings` line and exit 1, and a state directory that does not
stand is refused by name with exit 1.

A release of a record of this boot whose recorded controller's or
ENI's PCI function has left the host, as a detach inside the boot
leaves it, writes nothing at that address, runs no network command for
such an ENI, restores each other recorded device, removes the record,
prints one line for each function it skipped,
`skipped the controller <address>, whose PCI function has left the host, and removed the record`
or the same line with `network interface` in the place of
`controller`, on standard output and exits 0. The release takes a
function as gone in two cases. First, the record is of format 5, a row
of the identity table holds the recorded kind and PCI IDs, and the
function's directory at `/sys/bus/pci/devices/<address>` shows another
inode number than the mark that the record states for the device:
another function took the address, and the line then reads
`whose PCI function has left the host and whose address another PCI function holds`.
Second, the recorded address fails the release's device check, a row
of the identity table holds the recorded kind and PCI IDs, and the
kernel's listing of PCI functions, `/sys/bus/pci/devices` under a
whole `/sys` with no mount over the listing, inside it or under
`/sys/devices`, holds no entry of the address, by its read to its end
and by a lookup of the name. Where the record states a mark and the
address shows none, or the listing shows a function that fails the
check, or its read is not certified so, the release refuses with
`NotRecorded(<device>)` and keeps the record. Over a record of format 5
the release takes a function as gone ahead of its device locks and of
its look at the other owners' records, since a function that left does
not come back inside the boot.
A release that prints `released` passed a device at each recorded
address through its check and restored it. Over a record of format 5
that device showed the record's mark, so it is the function that the
record's bind moved. A record of format 4 states no mark, and its
check reads the PCI IDs and the driver and no serial: a controller of
the recorded PCI IDs that stands at the recorded address on `nvme`, on
`vfio-pci` or on no driver is restored as the record's own, whichever
volume it serves. A release with `--record` asks more there, as stated
below.
A release with `--volume <id> --detached` restores no controller, as
stated below.

Make a release or a bind only where no hosted client ran on this boot of
the host, whatever state directory it used and also where it has exited,
as the Entry conditions of RB-bind-volume state. The rule is the
operator's to hold: the tool reads no hosted client's history. Where one
ran, or where that cannot be shown, release and bind nothing, start
nothing on the host, leave a client that runs running and the record in
place, and escalate to the owner of the host's bindings.

A release of a state directory whose record names a bind of an earlier
boot clears the record. Where the record names
this instance and a boot ID of the kernel's form other than this boot's,
and each device it names stands at its recorded address with PCI IDs the
record admits, on its kernel driver, `nvme` for a controller and `ena` for
an ENI, which the record names as its original driver, the release
removes the record and moves no device: it writes no driver, no
override and no network state, leaves the directory's `bind.lock` and
`soak-store` in place, prints
`cleared the record of the earlier boot <boot>` on standard output and
exits 0. The bind then runs in that directory as a first bind does. The
release takes the state directory's lock, whose taking removes a whole or
empty staging file of the directory's records as for every bind and
every release that takes the lock, and the lock of each recorded
device, and holds each to the record of each `--other-state-dir` as
the item on `OtherOwner` states: on a host with other owners, give it
each of their directories that stands on the host now. A release decides by the record it
reads under the state directory's lock: where a bind of this boot has put
its record there since the read that showed the record of the earlier
boot, the same command restores that record's devices and prints
`released`. So keep every other bind, release and client start off the
directory from that read until the release has returned. The state
directory's lock refuses ahead of every
condition, and a device's lock and another owner's record ahead of the
conditions of the devices, each with its own line and with the record
kept. Where the release reaches a condition of the boot ID or of a device
and that condition fails, it keeps the record byte for byte
and refuses with `Mappings(Boot)`, before any driver write: a boot ID of
another form, in the record or as the host reads its own, a record that
names another original driver, or a recorded device that is absent,
holds other PCI IDs, sits on another driver or on none, as one bound to
`vfio-pci` again does, or whose driver link could not be read. For a
device, the cause line names it with the PCI IDs and the driver the
release read and the original driver the record names. An absent
controller has one exception, under `--detached`, which the paragraph
on that option states.

A release with `--volume <id>` names the volume it expects the record to
name, in either form of the ID. Behind its checks of the record's
instance and boot and ahead of every device lock, the release compares
that ID, in its `vol-` form, with the volume the record names. Where the
record names that volume, the release goes on as one with neither
`--volume` nor `--record` does: it restores a record of this boot and clears a record of an earlier
boot. Where the record names another volume, or none, as the record of an
ENI alone does, the release refuses with
`OtherVolume { expected: .., recorded: .. }`, which prints the expected ID
in the `vol-` form and the recorded volume as the record holds it, or
`None`, keeps the record byte for byte, takes no device lock, reads
no record of an `--other-state-dir`, writes no driver file and runs no
command. Every release with `--volume` or `--record` takes the state
directory's lock ahead of its read, and so does every release with neither
in a directory that holds a `bind.lock` or an entry at `mappings`. The taking removes a
whole or empty staging file of the
directory's records whatever `--volume` names, so a release that then
refuses has made that removal. When the named release's locked read
finds no `mappings`, it refuses with `Mappings(Io(..))` of kind
`NotFound` and exits 1. A release takes no
`--kind` and no `--serial`: under every kind a record names its volume by
the ID that the bind's `--volume` gave.

A release with `--volume <id> --detached` states that the named volume
was detached from the instance and stays detached. Over a record of this
boot, the recorded controller's address then fails the release's device
check whatever PCI IDs and driver stand there. Where a row of the identity table holds the
recorded kind and PCI IDs and the kernel's listing of PCI functions holds
no entry of that address, or the function there shows another mark than
a record of format 5 states, each as stated above, the release
skips the address, restores the record's ENI where it names one, removes
the record, prints the skip's line and exits 0. In every other case, as
where the function of the record's mark stands at the address, or any
function under a record of format 4, the release refuses
with `NotRecorded(<device>)` ahead of every VFIO group guard, driver
write and command and keeps the record: a controller that stands at the
address behind the detach, as one of another volume does, keeps its
driver and its override, on `nvme`, on `vfio-pci` or on no driver. A
release with `--detached` prints `released` in no case. While a function
stands at the recorded address of a record of format 4, the record stays, a release with
`--detached` refuses, and a bind in that state directory refuses with
`AlreadyBound`. The record goes by the same command once that function
has left the host, or behind a reboot by the clear of a record of an
earlier boot, which removes the record with no driver write where a
controller of the recorded PCI IDs stands at the address on `nvme`.
Behind a reboot the option gives that clear one more case, for the
recorded controller alone. Where the record names `nvme` as that
controller's original driver, a row of the identity table holds the
recorded kind and PCI IDs, the kernel's listing of PCI functions holds
no entry of the recorded address, as stated above, and the look that a
bind makes for the controller of a serial finds no controller of the
recorded serial, the release clears the record and prints
`cleared the record of the earlier boot <boot>`, the line of every
clear. That look reads the serial of each controller of the host's
controller listing under a whole `/sys` and answers `not-found` only
behind all of them. Where a controller carries the recorded serial, the
release refuses with `Mappings(Boot)` and keeps the record, and its
cause line names that controller's address: the volume then stands on
the host, and a bind with `--earlier-boot` binds it there. Where that
controller fails a later check of the look, the cause line says that a
controller carries the serial and names the look's end, and a bind
refuses at that check as well. Where the
look ends otherwise, as under a mount over the controller listing or
beside a controller whose serial does not read, the release refuses the
same way and its cause line names the look's end. A controller on
`vfio-pci` or on no driver has no entry in that listing, so the look
shows the controllers on `nvme` alone. A release with no `--detached`
refuses at an empty address as before, and a function that stands at
the address is judged as without the option. The
option changes nothing in the check of a
recorded ENI. `--detached` stands beside `--release` and `--volume`
alone: a release with no `--volume`, a bind and a `--move-kept` that name
it exit 2 with `choose one action`.

A release with `--record <identity>` names the identity of the record it
was licensed for: the volume and the PCI address of the record's
controller and the ID of its ENI, as
`nvme.volume=<id>,nvme.bdf=<address>,eni.id=<id>`. Copy each value from the
record's own line of that key at the read on which the release was approved,
and give the same values at every retry: an identity copied from the record
that stands at the retry names whatever record that is. A volume's ID is
`vol-`, or `vol`, and hexadecimal digits, an address is `dddd:bb:dd.f` in
lowercase, and an ENI's ID is `eni-` and hexadecimal digits. Each value is
compared letter for letter with the one that the record holds: a bind
records the `vol-` form, and a record that holds the bare `vol` form is
named by that form alone. A record can hold a volume or an ENI by a text
outside these forms, and no `--record` names it. A record of a controller alone is named by
the first two, which stand together or not at all, and a record of an ENI
alone by the last. The parts stand in any order, each once. Another text
exits 2 with the usage line. `--record` beside `--volume`, `--detached`, an
option of a bind or `--move-kept` exits 2 with `choose one action`.

Where the record differs from the identity in any part, the release
refuses with `OtherIdentity { expected: .., recorded: .. }`. A record that
holds a device which the command leaves out, or lacks one which the
command names, is another record. The refusal stands behind the checks of
the record's instance, boot, manifest and original drivers, and ahead of
every device lock, so it touches as little as that of `OtherVolume`: it keeps the record byte for
byte, takes no device lock, writes no driver file and runs no command. The
release takes the state directory's lock ahead of its read, and where that
read finds no `mappings` it refuses with `Mappings(Io(..))` of kind
`NotFound`. Where the sync of the directory behind that read fails as
well, the kind is `Other` and the line holds that error's text.

The comparison is of the three keys and of nothing else. The option names no
boot: that the record was written in an earlier boot, or in this one, is not
shown by it, and the operator reads that from the record's `boot` before he
approves the release. A later bind of the same devices at the same addresses
leaves a record of the same identity, so a release that is meant to clear
the record of an earlier boot can meet one of this boot, and it then restores
that record's devices. So keep every other bind, release and client start off
the directory from that read until the release has returned, those of a unit
that starts by itself among them, and put no other record there. For a disk
whose serial the bind's `--serial` gave, the volume is a name that the
operator chose, and the serial is not compared: two such disks bound under
one name at one address have one identity.

Over a record of this boot, a release with `--record` also holds each
device that it is to restore to the recorded identity, ahead of its first
driver write. A volume whose serial follows from its ID has to stand in the
record with that serial. The driver that the device stands on tells what else
can be read. A controller on `nvme` shows its serial: the look for the
controller of the recorded volume has to give the recorded address, and the
release then reads the serial once more on the PCI function that it holds
open there. An ENI on `ena` shows its MAC. On `vfio-pci` and on no driver a
device shows neither: the mark that a record of format 5 states then stands
for the identity, and under a record of format 4, which states none, the
release refuses. These refusals are `Unidentified(<device>)`, and they stand
behind every other check that precedes the first driver write. The MAC and
the mark are compared by every release, with `--record` and without, earlier
among those checks: another MAC is `Network`. Each of these refusals keeps
the record and writes no driver file for any device of the record; a
`Network` that the release answers later, at its network step, stands behind
its driver writes. An address that the release passes over, as stated above
for a function that left the host and for one of another mark, is asked
nothing. The clear of a record of an earlier boot writes no driver, so it
compares the record alone and asks no device for its serial or its MAC. The
ordinary restore of a controller, in a release without `--record`, compares
no serial with the one that the controller shows, and under a record of
format 4 it goes by the address, the PCI IDs and the driver. Three checks of
a release stand beside that restore, as stated above: the look at another
owner's record and the clear of a detached volume's record each read a
serial, and an ENI on `ena` is held to its recorded MAC.

The release writes the driver files of a device by its PCI address, as every
release does, and the kernel looks the address up at each write. The release
compares the address with the function that it holds open ahead of each write,
so a function that took the address ahead of a comparison takes no write
behind it. One that takes the address between a comparison and its write takes
that write. So attach and detach nothing on the host from the start of the
release until it has returned.

A bind with `--earlier-boot` binds again, behind a reboot, the devices
that the record of an earlier boot names. The record is the bind's one
licence: the bind runs only where the record names this instance, a boot
ID other than this boot's, and the devices of the command, which are the
volume under its `--kind`, with the serial the bind looks up, which is
the `--serial` or, where the command gives none, the volume ID's `vol`
form, and the ENI, each by its ID, with no volume and no ENI on one side
alone. The recorded controller takes its serial from the command's
source as well: a record of a controller whose serial is stated admits a
command with `--serial` alone, and a record of one that reports the
volume ID a command with none, so a directly attached `hdd` disk and an
`hdd` EBS volume of one serial text do not stand for each other. Ahead of
every lock of a device and with the record kept, it
refuses with `Mappings(Io(..))` of kind `NotFound` where the directory
holds no record, as ahead of a first bind and behind a release, with
`EarlierRecord(ThisBoot)` where the record holds this boot's ID, and
with `EarlierRecord(Devices)` where the record names other devices. It
refuses with `Mappings(Boot)`, as a release does, where the record's
boot ID or the host's is not of the kernel's form. It reads the record as
a file that root or the state directory's owner owns and that neither
group nor others can write, judged on the descriptor whose bytes it
decodes, and refuses any other file with `Mappings(Io(..))` of kind
`InvalidData` and the record kept. It reads no device at
the addresses the record names. Under one hold of the state directory's
lock it binds as a bind without the option does, with every check, and
that bind finds each device by its identity: a controller that came back
at another address binds, and a device that is absent or on another
driver refuses as at every bind. The consult of another owner's record
reads a record of an earlier boot by the serial and the ENI ID it names
and a record of the running boot by its addresses. So a controller that
came back at an address which the earlier boot's record of an
`--other-state-dir` names for another device binds, and a device whose
serial or ENI ID such a record names is refused with `OtherOwner`
wherever it stands. A state directory that a reboot empties, as
each one under `/run` and `/var/run` is, the default among them, holds no
record behind the reboot, and a bind with the option refuses there for an
absent record at each boot. A bind with the option reads the record
as a release does, so each refusal of that read carries the two lines a
release prints for it, and `EarlierRecord` carries two of its own. The
record of the earlier boot stands until the bind's own
record takes its name at the bind's `mappings` step, ahead of the first
driver write, so a bind that refuses ahead of that step leaves it byte
for byte. Each record write of a bind with the option replaces the entry
at the record's name by one rename, under the state directory's lock, so
the directory holds a record at every moment of the run. A bind whose
`mappings` step fails, and one that refuses behind that step and ahead of
its first driver write, writes the record of the earlier boot back in the
place of its own, byte for byte as it read it. A bind that refuses behind
a driver write with its devices back on their kernel drivers writes there
a record of the earlier boot's ID that names the devices this run
resolved, at the addresses whose locks the run holds. The next run with
the option binds over either. A refused bind whose restore failed keeps
its own record, as `Unrestored` does at every bind. Where the write of
the earlier boot's record fails, the tool prints
`mappings failed: <error>; device now <device>`, with that write's error
and the bind's refusal in `<error>` and the device at the address this
run resolved. A bind whose own `mappings` step failed for want of room or
on a read-only file system, and behind which the tool reads the record of
the earlier boot byte for byte, exits 75, and every other end with that line exits 1. Where that write failed ahead of its rename, the record
that stood at the record's name ahead of it stands. That is the bind's
own record, of this boot and over devices on their kernel drivers, where
the `mappings` step had put it there, and each later run of this boot
with the option refuses with `EarlierRecord(ThisBoot)`. It is the record
of the earlier boot where the `mappings` step had failed ahead of its own
rename, and the next run with the option binds over it. A run that a kill ends leaves the record of
the earlier boot or the record of its own bind, which the next boot
reads as one of an earlier boot. The same holds behind a power cut on
XFS and on ext4 with its journal and its write barriers, where a rename
replaces an entry whole; on another file system the tool states nothing
for a power cut. The cases behind these sentences end a run by an unwind
in the test's process on a running host, and no run cut a host's power.
A bind with the option takes its peers from the command alone. Where the
record names a peer that the command leaves out, the run prints
`eni: the record of the earlier boot names peers that this command leaves out: <addresses>`
on standard error, with each such address once. It hands the line over as
soon as it has read the record, ahead of every check of a device and of
its own record, which names the command's peers alone and replaces the one
record that names the others; so the line stands ahead of the run's
`owner lock:` lines, and a run that is killed later has handed it over. It
refuses nothing for these peers. A run that ends ahead of that point
prints no such line and leaves the record: one at exit 2 or at a line that
the tool prints ahead of a bind, `instance metadata: <error>` among them,
one at the `Lock(..)` of the state directory's lock or at `Marked:`, and
one that the record itself refuses, by `Mappings(..)`, `EarlierRecord(..)`
or `Host`. The line is a best effort as the last lines are: a standard
error with no room for it within two seconds loses it, and the run goes
on.
A bind that completes prints
`cleared the record of the earlier boot <boot>` and then its `bound`
line on standard output. A command line whose first word is
`--earlier-boot` takes no `--help`, `-h`, `--version` and `-V`, at any
place: it exits 2 with the usage line ahead of every answer, so behind
that first word exit 0 is a bind that completed.

Beside the bind's record the state directory holds three files that
`kestrike-bind` neither reads nor writes. An owner's fresh attach of the
bound volume and a workload run of `kestrike-soak` need all three, and
read each as a regular file of the directory's owner whose permission
bits are 0600:

- `host.key`: the 32-byte key under which the host's assignment
  verifies.
- `assignment`: the host's assignment of 658 bytes, which names the
  instance, the volume and the attachment the host serves.
- `authority`: the local record of 512 bytes, which binds that
  instance, volume and attachment to the host's ID and key. An attach
  needs it in place where the volume's shard record counts an attempt of
  this attachment, as at a restart; where the record counts none, the
  owner's fresh path writes it.

No default build of a shipped program writes `host.key` or `assignment`,
so both reach the directory from the deployment; a lab build of
`kestrike-owner` writes them for a lab host with `init`. An owner writes
`authority`, on its fresh path and at a standby's enrollment, and can
leave two records of its own beside it, `authority-refused-<digest>` and
`authority-unconfirmed-<digest>`. Remove, rename and edit neither.

The device acceptance mode of `kestrike-soak` attaches the bound volume
from the bind's record, reads none of the three files, and prints a
device line with `verdict=accepted` or `verdict=refused`. The verdict
reaches this far for each kind a bind takes:

- `ebs`: it judges S1, that a completed write is durable, and S2, that
  a write of the atomic unit lands whole or not at all. It judges
  neither S3, whose line prints `reservations=` where the controller's
  Identify data decodes, nor S4, which holds no reading at attach. The attach itself refuses a controller without
  extended host identifiers or without room for its reservation share,
  and prints no S3 line beside that refusal.
- `nvme`, and `hdd` on an `st1` volume (PCI pair `1d0f:8061`): it
  judges S1, S2 and, of S3, `shared_namespace=`, and its S4 line names
  the label that an owner reads at its open, in every build: the mode
  reads no label. A verdict of `accepted` states that
  the four supplies judged the device. It does not state that a build
  serves it: the soak run opens a mapping of either kind where its
  attach admits the state directory's `authority`, and no other
  shipped program serves either.
- `hdd` on a directly attached disk (PCI pair `1d0f:cd02`): it judges
  S1, S2 and, of S3, `shared_namespace=`. S4 refuses for want of a
  mechanism in every shipped build, so no attach of such a disk reads
  `accepted`.

On no kind does the verdict judge the shape of a workload's run, its
queue depth and its largest transfer.

The root of a shared drive. One process of several owners shares one
drive, and its state root holds one record for each device: the drive's
in the root itself, and the interface of owner `<k>` in the directory
`owner.<k>` below it, `<k>` from 0 to 7. No build that this text ships
with starts such a process: the binds are stated for the state they
leave. Bind the drive first, with `--volume` and no `--eni`, then each
interface with `--eni`, its `--peer` addresses, `--owner-file` and no
`--volume`:

```sh
kestrike-bind --wc-manifest <file> --volume <id> --kind nvme --serial <text> --state-dir <root>
kestrike-bind --wc-manifest <file> --eni <id> --peer <ipv4> --owner-file <file> --state-dir <root>/owner.0 --other-state-dir <root>
```

Each bind names with `--other-state-dir` the directories that stand by
then: one that is not made yet is refused as a directory that could not
be read. A bind in such a root also reads the root's other records
itself, named or not, ahead of every check of a device but for
`Root(Above)`, and refuses:

- `Root(DriveAlone)` where the record of the root, or a bind in it, names
  an interface while an `owner.<k>` holds or asks for a record.
- `Root(FunctionAlone)` where the record of an `owner.<k>`, or a bind in
  it, names a volume.
- `Root(Inside)` for every other state directory inside one that holds a
  record, `owner.8` and `owner.0/owner.0` among them. A bind with
  `--earlier-boot` goes over a record of its own that stands below such a
  one already, so it refuses only for a record above that names a volume,
  a serial or an ENI of its own, or that it cannot read, and for one of
  this boot or of another instance that names the address of its device.
- `Root(Above)` where a directory that `--other-state-dir` names lies
  inside the bind's own state directory and is no `owner.<k>` of it, at a
  bind without `--earlier-boot` alone. The bind judges the directory that
  it opens there to read the other owner's record, so a name that leads to
  no directory refuses with `Mappings(..)`.
- `OtherOwner` where another `owner.<k>` of the root records the same
  ENI, of this boot or of an earlier one.

Two binds of one root at once can each miss the other's record, so make
them one behind the other. A directory called `owner.<k>` whose parent
holds no record is one owner's own directory and takes a volume and an
interface as before.

A release acts on its own directory alone: the release of one interface
leaves the drive and the other owners bound. Stop the process, release
the interfaces, and release the drive last: the record of an interface
alone reads as a client's once the root holds no record. The mark of the
boot bars the directory that holds it, and one in the root bars each
`owner.<k>` below it as well.

Release each binding before installing another build or changing the
running kernel or VFIO modules: a release that restores devices applies
the running
binary's kernel and VFIO checks to the running host against the manifest
the mappings file records, and refuses a binding those checks reject
with `Wc` before any driver write, keeping the mappings file. A release
that clears the record of an earlier boot writes no driver file and runs
none of those checks, so it clears under another kernel or other VFIO
modules than the record's manifest names.
The tool writes mappings format 5 and reads formats 4 and 5; format 5
is format 4 with a mark of each recorded device's instance, the inode
number of the function's directory under `/sys/bus/pci/devices`, which
the bind reads ahead of its record, behind its second check and again
behind its move. A mark is compared within its boot alone: each program
holds the record's instance and boot to the running ones ahead of the
mark, since a later boot can give another function the same number. It refuses a
mappings file of any other `format`. Where the file's one `format` line
names another format, the refusal names that format and this build's, and
within step 9 of RB-wave the
build that wrote the file releases its binding. It can also refuse a file of its own `format` whose
values break a rule its read holds, though an earlier build of that
format admitted the file; the refusal names the field.
