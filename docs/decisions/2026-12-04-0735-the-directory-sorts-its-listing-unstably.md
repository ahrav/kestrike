`Directory::new` sorts a listing's hosts and shards with
an unstable sort, and `ShardEntry` states an alignment of eight. Reason:
with `Layout` four-byte aligned a shard entry's fields end at 28 bytes,
and the stable sort's insertion step kept the entry it moves on the stack
where it kept the wider entry in registers, a few instructions more for
each entry moved. The order of equal keys decides nothing: a listing with
two entries of one host or one shard is refused whatever their order. The
entry's fields in another order under `repr(C)` were weighed and left the
stable sort two instructions an entry moved above its former count.
