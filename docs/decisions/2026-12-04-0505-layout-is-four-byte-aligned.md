`Layout` is four-byte aligned
(`#[repr(Rust, packed(4))]`), and a compile-time assertion holds
`VolumeRecord` at 112 bytes. Reason: the
record's shard, four bytes, took the record from 112 to 120 bytes, since
`Layout` ended in four bytes of padding that no neighboring field can use.
A zone observation holds three records a shard and the store client moves
a record for each read, so every tick and every recovery paid for the
eight bytes. Three other forms were weighed. A `VolumeId` without its
`vol-` prefix saves four bytes and can no longer lend its name as a
`&str`. One field for the record's four one-byte enums and its force mark
changes every literal of the record. Boxed slices for the pairs and the
events save sixteen bytes and take `push` from every writer. The cost that
stays: code reads a field of a `Layout` by value, since a reference to
`units` may be unaligned and the compiler refuses it.
