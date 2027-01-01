# 2027-01-01. A port that attached and never started stops itself where an unwind drops it

The drop of an ENA port (`impl Drop for EnaPort` in
`crates/kestrike/src/native/ena.rs`) stops a port that holds its lease
on a thread that unwinds, whether or not a start gave it a receive pool:
the clear of its bus mastering read back, the driver's stop, and the
card's reset read back, by the port's own stop, under the drop's catch.
Where that stop gives no proof, the port is marked lost and asks its
supervisor, as a started port does there.

Before this decision the drop stopped only a port that a start had given
a receive pool. A port takes its lease at its attach and its receive
pool at its start. Seven stages of the bring-up stand between the two:
map, verify, the caller's check, the view and the three pools. An unwind
in one of them, or in the port's start ahead of the pool's handover,
dropped the port with nothing stopped and nothing asked. So did an
unwind out of the release's stop of such a port, whose own reset the
drop did not ask again.

What a caller of the bring-up then read:

- The hardware cases' shared runner (`stopped_or_held` in
  `crates/kestrike/src/net/ena_hardware_tests.rs`) asked the stages'
  stop, read bus mastering off, found no request on its record and
  resumed the unwind, on a host with no IOMMU as well. Its own text says
  that this stop is no proof of the card's reset.
- The hosted start's polling thread asked the same stop and resumed the
  unwind with no hold armed.

With this decision the unwind leaves a card whose reset was read back,
or a request to contain: on the runner's record, which holds its thread
unless the host shows the function under an IOMMU, and at the hosted
start's supervisor, which contains.

On a thread that does not unwind the drop is unchanged: a start that
returns hands the port to its release, whose port's stop stops it. A
port with no lease, as one dropped inside a refused attach, stops
nothing on either thread.

The invariant: no memory that a device can still write is given back.

Reason: an unwind runs no release, and the function's bus mastering that
reads off does not show that the card writes no more. The port's stop is
the one place that resets the card behind an attached port, and the
release calls it for a start refused at these same stages.

What it costs: an unwind in those stages makes the port's stop inside
the unwind: its writes, the driver's stop of a port that never started,
and the reset's two waits. Over a card that shows no reset the start
ends behind a request to contain where before it resumed its panic.

Not held by this decision: an unwind of a start with no port attached,
in the registration's stage, the caller's attach or the port's attach.
No port exists there to drop, and the caller's ask stays the claim's
stop alone.

Not shown: the cases run over scripted stages and a scripted card. No
start was run on a device for this decision. The hardware case whose
caller's check unwinds now has its port stopped and reset inside the
unwind, ahead of the driver's close at the process's exit; that order
was read, and the stop of a port that never started is the one the
release of a start refused at its view already makes ahead of the
driver's close.

Rejected:

- A hold in the runner behind every unwind on a host with no IOMMU. It
  would hold each case whose body's check fails behind a started port
  that its drop stopped and reset.
- A request to contain from the port's drop with no stop made. It
  writes nothing to the device, and it holds every such unwind where a
  reset read back would show the card silent.
