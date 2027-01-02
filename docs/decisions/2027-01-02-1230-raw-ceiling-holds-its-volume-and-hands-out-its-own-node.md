# 2027-01-02. The raw ceiling holds its volume open and hands the writer a node of its own

This is about the second copy of the raw driver, `io2_ceiling/` under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`. The entry of
2026-12-27 in `docs/DECISIONS.md` that describes the copy, "The raw driver of the
class `characterization` stands twice in the hardware tests", says two things of
it that no longer hold:

> reads the volume's node with no open for data

> A node whose policy refuses an open for data passes the admission, and
> `fio-run` refuses it.

**What holds now.** No open for data comes ahead of the check of the node's type,
number and serial. Behind that check the admission opens the node for reading,
through the pin that was checked, compares the number and reads the serial once
more under what it then holds, beside the two reads that the entry names, in the
probe and in the node's check, and holds the node until the run ends. A node
whose policy refuses that open is refused at the admission, ahead of the run's
mark.

The run makes a block node with the held number in its locked state directory and
hands `fio-run` that node. It refuses ahead of its mark where it cannot make one,
and it never hands out the caller's name in its place.

**Reason.** A pin that opens nothing keeps the directory entry and not the
device's number: the number could pass to another volume, and the caller's name
could lead to one, between the check and the writer's own open, and the run
could still end as a good one. The kernel gives the number of a device that is
held open to no other device, so a node made with it leads to the held volume
alone. `fio-run` refuses a name that leads through procfs and takes no
descriptor, so neither the held descriptor nor its name could be handed over.

**What is given up.** The admission opens the checked volume, so its driver's open
runs there and can wait, which it did at `fio-run` before. A node whose policy
refuses the open no longer passes the admission. The operator still reads the tools'
help ahead of a run: it tells tools that read the held descriptor's name again from
tools that open the path anew, and another process of root could replace the run's
node between the two.

The rest of the entry stands.
