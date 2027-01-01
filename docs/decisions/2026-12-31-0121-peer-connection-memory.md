# 2026-12-31. Reserve the memory of a peer's connections at the open

The banks of a read, the queue of sends and the controls of
`block_volume::link::queue` have their room from the open on and allocate
nothing behind it. So a peer's traffic can neither grow the member's
memory past its budget nor fail an allocation in the middle of a stream.
A read lets no more frames come whole than the caller has places for,
whatever their kind, and a read that is observed at the cutoff of a turn
keeps its bytes for the next one.

The owner of the banks checks the budget ahead of the open, asks whether
the queue is full ahead of a push, and closes the pass while any bank
holds a whole frame. One bank cannot see the other streams.
