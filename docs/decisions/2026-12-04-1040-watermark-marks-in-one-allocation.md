`Watermark` keeps its marks in one allocation in entry order, one mark an
entry, and finds a mark by binary search, where it kept a B-tree map; a
result of a held key is checked and raised with one search. Reason: a log
that keeps the watermark it last recorded, as the simulated store's and
every in-memory log does, copies the whole watermark once a record and
drops the copy it held. A map's copy allocates and fills a node for every
few marks and its drop visits every mark, so at 64 shards that copy and
drop were more than a third of a reconciler step over such a log, and with the
release profile at one codegen unit they read slower than at 16. One
allocation makes the copy one allocation and one copy of the marks and
the drop one release, at any unit count. The cost: a mark of a new entry
moves the marks above it, where the map found a leaf, so the first mark of
a record in a watermark of a hundred thousand marks moves megabytes; it
comes once a record, beside the log write that makes it durable. The file
format, the order of the encoded marks and every refusal of the decoder
stay as they were, and the decoder sorts the marks of a file whose slots
hold them in another order.
