# 2026-12-31. Give the local port of a block volume a stream frame of its own

`block_volume::serve_port` carries the calls of one attachment between the
program that holds the block device and the member's process, on one host. A
request is 40 bytes ahead of a write's body, and a reply is 32 bytes ahead of a
read's. The module's comment lists both layouts.

The frame of `block_volume::link` does not serve here. It names a formatting, a
seat and a run, which a caller of the volume does not know, and it has no field
for a queue tag, an operation, a range or a terminal. The frame of `net` is one
datagram of the cache's request protocol, with an object's key.

A request opens with a version. The two programs are started apart, and nothing
holds them to one build: the program that holds the device stays up while a
member's program is replaced, since a request that arrives while it is away can
fail. Without the version, a header of another layout could be read as valid
fields of this one. The word is the first of the header and stays there in every
version, so a reader refuses another version by those four bytes, also where that
version's header is shorter than its own.

A reply has no version. A member answers only a request that it took, so the reply
is of that request's version.

Neither header has a family. A stream is opened for one attachment and carries one
kind of header each way, and the attachment's name, which the launcher gives once,
refuses a stream that was opened for another.

Neither header has a checksum. The bytes go from one process to the other through
the memory of one host, with no wire and no device between them. A sum would cost
each end a pass over up to 128 KiB a call. Damage in that memory ahead of the
member's check word over each payload block is found by nobody. This holds inside
one host alone: a stream that leaves the host needs a seal as the link has it.
