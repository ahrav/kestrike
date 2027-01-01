# 2027-01-01. A hosted start reserves the room of what grows with its entries ahead of its launch

A hosted start reserves, on its calling thread, the room of every block
of its polling side and of its request driver's table that grows with
`entries`, behind the configuration's checks and its reservation of the
process's one environment, and ahead of the completion table, the
polling thread and every native stage. A start that cannot reserve the
room is refused as `ConfigError::EntryStorage`, naming `entries`.
Before, the polling thread allocated those eleven blocks behind the
last stage of the native bring-up, with the port started, by
allocations that end the process where the allocator refuses them.

The memory of the request driver's own table is a member of
`DriverMemory` that the caller supplies: `DriverMemory::table`, a
`TableMemory` of `crates/kestrike/src/net/driver/config.rs`. The member
is required. `TableMemory::reserve` allocates the table's seven blocks,
once, each by a reservation that the allocator can refuse: the
operation records and their free IDs, the occupied set, the set of the
entries a turn's step reads, the waiting queue, and the buckets and the
links of the index of sent pending invalidates. The memory holds no
value. `Driver::new` allocates none of the blocks. It fills the
records, their free IDs, the two sets and the index into their room,
and the waiting queue stays empty until a submit. It refuses memory
reserved for another count of entries than its configuration's as
`DriverError::Entries`, the kind of a table of no operation.

The start's four further blocks are its polling side's: the records of
the requests it drives, its list of them, a turn's work and a turn's
reports. `Reserved::of` of
`crates/kestrike/src/native/hosted/runtime.rs` is the one place a start
allocates the eleven. The start's first half, `reserved`, calls it, and
the launch hands the room to the polling thread, which builds the
runtime's body and the driver in it, behind the bring-up's stages. That
build fills the records of the driven requests; the list of them, a
turn's work and a turn's reports stay empty until a turn uses them. The
calling thread hands each block over with no element in it.

A start between its two halves holds the room and the reservation
together, and gives the reservation back last: the room is freed while
the process's latch is still set.

What a caller sees, for a start whose one fault is a block the
allocator refuses:

- The Rust start returns `StartError::Config` of the kind
  `EntryStorage`, whose `field` reads `entries`, with no thread
  spawned and no stage run. Nothing of the room is kept, and the
  refusal gives back the reservation this call took, so this call
  spent no start. Before, the process ended where the allocator
  refused the block, with the port up and no release run.
- Two things correct the refusal: memory freed in the process, or a
  lower `entries` where the lower count still holds for every client,
  at or above each client's `caps.slots`. Neither is promised to start:
  every other check of the configuration judges the new value, and a
  start that another thread of the process made meanwhile stands.
- `Config::engine_bytes_needed` runs the load's checks alone: it takes
  no latch and reserves no room for the entries, so it does not answer
  this kind. It does allocate.
- The client program `kestrike-client` ends such a start ahead of every
  stage: its end record's `failed` reads `unstarted`.
- The C start returns `KESTRIKE_START_CONFIG_ENTRIES` (122), the number
  the two older refusals of `entries` have, `ConfigError::Entries` and
  `ConfigError::EntryBytes`, and that the boundary returns where it
  cannot reserve its own places for the count. A C caller cannot tell
  the readings apart by the number, and the call spent no start under
  any of them. The number stood: the C start numbers a refused
  configuration by the field name of its refusal, and `entries` had
  122. No number, no layout row, no exported name and no version of
  the C interface changes.
- A Rust caller that builds a `DriverMemory` reserves a `TableMemory`
  for its configuration's count of entries and names it as the member
  `table`.
- A Rust caller that matches each kind of `ConfigError` gains an arm
  for `EntryStorage`. No value of the configuration is at fault for
  this kind, so a caller that tries a refused configuration again only
  behind an edit does not start again for it.
- The process holds the room from the start's first half on, ahead of
  the bring-up. A start that a later stage refuses drops it with the
  rest of what the start held.

Reason: an allocator's refusal behind the port's start ends the process
with the device started and no release run. Ahead of every native step
the same refusal costs nothing to take back: the start returns it, and
the call spent no start.

The refusal is a kind of its own because its correction differs from
the older kinds': a count of entries below a client's request slots is
corrected by raising `entries`, and a count the process cannot reserve
for by lowering it or by freeing memory. One kind for both would leave
a Rust caller unable to choose.

What the decision leaves as it was:

- The budget of `dataplane.engine_bytes` is debited for the blocks at
  the start's `Memory` and `Driver` stages, by the same size functions,
  in the same order.
- The completion table's own records and buffers are allocated on the
  calling thread by allocations that end the process where the
  allocator refuses them. No native step was taken by then.
- What grows with the request slots is still allocated behind the
  port's start, as
  [the hosted client's guide](../agents/hosted-client.md#what-a-start-reserves-ahead-of-its-bring-up)
  lists it.
- A reservation that succeeds says nothing of memory the kernel grants
  and later cannot back.

This decision replaces none.
