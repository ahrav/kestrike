# 2027-01-02. A record can say that no stop is shown for its controller, and a release gives the controller of such a record to nobody; no bind and no release shows a controller's stop

The ruling was made in place of the repository's owner.

**What this does not do.** No bind and no release stops a volume's
controller or reads a stop of one back, and no program writes the line this
entry is about. A bind takes the controller from the kernel's `nvme` driver
with no reading of its stop, as every bind before it did, and a bind or a
release that ends without the cause below has shown no stop. How a bind
could show a controller off ahead of its driver's frees is not decided.
What stands here is the part that such a bind, and the like for a network
function, would rest on.

A record of the binder can end with the line `nvme.stop=unshown`
(`STOP_UNSHOWN` in `crates/kestrike/src/bind/mappings.rs`). The line says
that no stop of the record's volume controller is shown. Every read through
the record's parser (`Mappings`) refuses a record that holds the line, as
`Format("nvme.stop")`, so no start of an owner or of a hosted client reads
one. Two reads admit the line as the record's last, both the binder's,
through `Mappings::read_recorded_pinned`: its read of its own record
(`OwnerLock::mappings_digested_of`), by which a release reads the record it
is to finish or to refuse, and its consult of another owner's record
(`Binder::check_unrecorded`), which has to read the devices such a record
names. A case holds the crate's sources to those two callers.

The line takes no new format number. A build ahead of it refuses each line
whose key stands in none of its key lists, and a case holds the line's key
to none of the lists of formats 4 and 5. So a host that runs an earlier
build beside a record with the line starts no owner over it either.

`BindError::StopUnshown` (`crates/kestrike/src/bind/stop_shown.rs`) is the
cause of a bind or a release that ends because the stop of a function is
not shown. The release below is the one place that returns it. Behind it:

- Nothing is restored. The function stays where the refusal found it, on
  `vfio-pci`, on its kernel driver with the binder's override or on no
  driver. It is not given back to its kernel driver, whose probe would start
  it anew over memory that nobody can account for.
- The record stays.
- The mark of the boot, the entry `cell-unstopped`, is laid in the state
  directory (`Binder::marked`), so each later bind, release and start of the
  boot in that directory refuses. It is the mark that an owner's start lays
  for a device whose stop is not shown; there is no second mark. Where the
  lay fails the cause says so.
- `kestrike-bind` prints the cause, exits 1 and asks for a stop of the host
  by the platform. The bind unit starts no bind again behind that status.

A release of a record of the running boot that holds the line finishes only
where the record's controller stands on its kernel driver, where nothing was
taken from that driver. The release reads the driver link at its consult and
again at the restore's own read, under the device's lock. Where the
controller stands on `vfio-pci` or on no driver the release ends with
`StopUnshown`, writes no driver file and keeps the record byte for byte. A
record of an earlier boot is outside this rule: the line speaks of the boot
that wrote it.

Reason: at its removal the kernel's `nvme` driver asks the controller for a
shutdown, drops the answer and frees the memory of its queues and of its
requests. A controller that was not off at those frees can write into that
memory once another user has it, and nothing reads a stop back. Where a
program ends behind the unbind, no later program can make the reading in its
place: the driver ends its wait for the controller with no line where the
process that wrote the unbind is being killed. So a record has to be able to
say, for every program that reads it, that the stop was not shown.

Limits. The release's two reads of the driver link are separate reads of a
link that another program can change between them; a hand that moves the
function between drivers outside the binder is as open as before. The
network function has no such line here. The cases run over the module's
fixture, which plays the kernel's driver files and is no kernel.

Three tools of the hardware lane split a record's text by a rule of their
own and know no such line: the launch of the tools crate
(`hardware_host/launch.rs`) and its fault-injection controller
(`fis_controller/mappings.rs`) take the volume and the functions from a
record that holds it, and the lab's road
(`tools/measure_raw/disk/spdk.rs`) holds four lines of the record to the
drive it marked. None of them opens a device by what it read there: the
launch and the controller start a case, whose own attach reads the record
through the parser, and the lab's road reads the record only behind a bind
that answered as done. The cell's own orders
(`storage/device/spdk/hardware_tests/cell/`) read through the parser first
and refuse the line. Not checked by this change: that a fault case reports
itself ready, which is what the controller's fault waits for, only behind
its read of the record under the owner lock.
