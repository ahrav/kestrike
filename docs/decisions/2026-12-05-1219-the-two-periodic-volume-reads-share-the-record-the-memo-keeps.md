`Client::read_volume` returns the volume record in an `Arc` it shares
with the client's memo, and the serving owner's View (`Done::View`) and a
waiting host's role read (`Surveyed`) carry that shared record where they
carried a copy. A read that finds the record changed keeps the new value
in a new allocation unless the memo is the old one's only holder, so a
record a caller holds never changes (SHARED-IS-FIXED of
`storage/store/client/volume_memo.rs`). The owner's pair drop, the one
caller that writes over a View's read, takes a record of its own at that
View (`Read::unshared`). The memo stays one pointer of the client: its
first fill makes two allocations, the box of the kept bytes' handle and
the shared record. Reason: the memo's hit copied the kept record, two
allocations a read, so a takeover with the Views of its tenure read three
allocations above a client without the memo at every span. A shared
record makes a hit allocate nothing, which repays the fill at the first
View and saves two allocations at each later read. Two other designs
were set aside. A fill at the second sighting moves the fill's cost into
the tenure's first View and repays nothing. Storage allocated at
`Client::open` charges every client, the reconciler's too, which never
reads through the memo, and its first read still copies the value. A
third form was built and measured: the kept bytes' handle held in the
client itself makes the first fill one allocation, and makes every client
16 bytes larger, which read two instructions more on the restart
sequence, whose span moves a client once. It is not taken, since it makes
a path that never reads through the memo slower. `Arc<Read<VolumeRecord>>`,
the form a coverage page's basis has, was not taken either: a volume read
takes its version from the store's reply at every read, so the version
belongs to the read and not to the kept value. The sharing adds one
step across threads: the owner thread drops a View's record while the
lane thread reads the memo. The same change holds it with a Loom case,
`volume_memo_model`, and opens no ticket for it: the case runs the
production `VolumeMemo::decoded` over loom's `Arc` against a holder that
copies and drops its handle on another thread, and its control is a memo
that writes over a held record. For that build the shared pointer is
named once, `SharedVolume`, and the Loom lane switches it there. The
debt: the pair drop copies the record once where a `Client::replace`
over a shared base read
would copy nothing; that would change the signature every exact-version
write shares for one caller that runs a handful of times in a tenure.
