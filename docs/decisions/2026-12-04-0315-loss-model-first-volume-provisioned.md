The loss model `quint/loss.qnt` starts one first volume
provisioned and the other active: volume 1, shard 1's, holds the unused
record `Reconciler::provision` leaves, and volume 2 stays a first volume in
use. Its typed flip admits the other shard's first volume whatever its
record reads. Reason: the product holds both records of a first volume, and
the spare naming's refusal of an unused record that names no shard needs
the first. Every root and nearly every recipe of the model works on shard
1, so with volume 1 provisioned each flip the searches and the directed
traces take displaces a provisioned record, and the flip's write that
leaves it active is searched and replayed. With volume 2 provisioned no
root reaches a flip that displaces it. With both provisioned no search
holds an active first volume that names no shard, the record a retirement
and a flip meet for a volume in use.
