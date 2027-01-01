# 2027-01-01. A write of the DynamoDB class counts as committed on the table its handle opened alone

`Table` of `crates/kestrike-aws/src/dynamo.rs` addresses its table by name,
and a name can come to stand for another table. The rule ONE-TABLE of that
file holds each write to the opened table, and each read of a handle that
has written, since a holder can find a write of unknown outcome in what it
reads. A success counts where its reply ends within 5 seconds (`STANDS`)
of the start of the last call that the opened table is known to have
served, or where a `DescribeTable` asked behind the reply names that
table. Behind any other description the call has no answer, and a write
reads unknown. Another id becomes the namespace of the handle too. From
then on the handle sends nothing and refuses each read and each write, for
good: a value of the other table would stand in the old handle as its own,
and a write would rest on it. The store client withdraws by its rule
NAMESPACE at its next call, whatever record that call names, and a process
that goes on opens the table anew. A `ResourceNotFoundException` withdraws
nothing: a table can be away and come back as itself, and the next success
then asks for a description, however soon it comes, also where the handle
has built no write.

The description belongs to the call that it shows. It runs under the
deadline of the one write that it certifies, so a short ask ends inside its
250 ms and is brisk only where the description came back in time as well.
Behind several writes of one call it runs under the full deadline, which
each write beside the last one has.

Reason: no reply of a read or a write names the table that served it, and a
record in the table goes back with the table's rows. A description behind
each call would take one account's limit of 2,500 control-plane reads a
second from the fleet, and would end every write while that plane is away.
An owner reads its records every 2.5 seconds, so its replies follow each
other inside the 5 seconds: it asks once behind its start and once behind
each longer silence. A handle that has built no write asks for none while its
table stands. The reconciler reads every 10 seconds and sends no write, so a
rule for its reads would ask behind each tick. Such a handle that made no
call while the name stood empty reads the other table until its first write,
which finds it.

The rule rests on two times of the service that its pages do not bound, the
row ONE-TABLE of `docs/storage-assumptions.md`.

Not chosen: an outcome of its own in the store contract for a write on
another table. The client's rule NAMESPACE already refuses a store that
reports another instance.

Not chosen: the gate in the store client alone. One call of the client can
send twice, and the second send would pass it.

Not chosen: a write that counts once its record stands on the table's
stream as read at the open. It rests on neither time. Each host would read
the stream, where a shard of a stream takes two readers, and each write of
the shard record would wait for the stream.
