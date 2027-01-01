# 2027-01-01. The hardware runner's hold for a stage's device builds no notice and reads no host

Where a start of the hardware cases' shared runner (`stopped_or_held`
in `crates/kestrike/src/net/ena_hardware_tests.rs`) ends with the
device of its role's stage unstopped, the runner parks its thread with
one of three fixed texts and reads no host:

- the stage's device alone, where the network function's stop is shown
  and no request to contain is recorded;
- the device's sentence and the function's, each on a line of its own,
  where neither stop is shown;
- the device's sentence and a second one for the function, where the
  function's stop is shown behind a recorded request to contain. The
  second sentence names the request and the clear, which is no proof of
  the card's reset, and says that the host was not read for an IOMMU.

Before this decision the runner built the notice of two sentences with
`format!`, and behind a recorded request it first read the host through
`protected`, which clones a host and builds paths. Both allocate at the
place where the hold is owed. A refused allocation ends a Rust process,
and there it would end one whose device may still reach memory.

The reading of the host stays with a start whose stage's device is
stopped and whose record holds a request: there the hold rests on the
reading, and the notice says what it showed.

Reason: the hold for an unstopped device is owed whatever the host
shows, so nothing that takes memory stands ahead of it. The storage
side's park writes its notice and waits with no allocation of its own.

What it costs: behind a recorded request, a park for a stage's device
on a host that shows the network function under an IOMMU writes a
second line where it wrote one, and on a host that shows it under none
the second line says that the host was not read where it said that the
host shows the function under none.

Not shown: the cases run over scripted stages, a scripted controller
and the test build's allocator, which refuses every allocation of the
process from the answer of the runner's last stop to the park's hook.
No run has shown a host whose allocator gives no memory there.
