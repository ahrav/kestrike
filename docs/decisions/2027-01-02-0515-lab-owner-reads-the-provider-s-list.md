# 2027-01-02. A lab owner whose file names a region reads the provider's own list of its volume's attachments

A lab build's owner reads the list of its volume's attachments from the provider where its configuration
holds the key `region`, and from its configuration where the file holds no such key. The entry of 2026-12-17
on the configured listing (`LabListing`) stands for a file without the key, with its limit: no run under
that listing is evidence that a control plane reports the loss of an attachment, or for the detector. The
entry of 2026-12-15 on the key `attachment` stands as well: the key is required in each file and keeps its
worth under a region, where the start holds it to the verified assignment's instance. The entry of
2027-01-02 in `docs/DECISIONS.md` gives the reason for two sources behind one trait.

**The setting.** `region=<name>` is an optional key of the owner's file
(`crates/kestrike/src/host/config.rs`), in the form of the reconciler's `region`: the name of the region
whose EC2 endpoint is asked. It names no credential. It stands under the lab cfg alone: a build without the
cfg refuses the key by its name, as it refuses `store_call_us`. The loader holds the value to the form in
which the provider's client takes a region, by the one function both call
(`kestrike::host::config::endpoint_label`), so the loader admits no region that the client refuses. A
region beside `owners` above 1 is refused as `RegionOfRanges`: the owners of one device
hold ranges of a drive that the provider lists as no volume, so each read would return no list. The loader
reads no mappings, so it cannot tell a single owner of such a drive; its file names no region by its
operator's hand, and where it does, each read returns no list.

**The client.** One function of the owner binary makes each list
(`crates/kestrike-aws/src/bin/kestrike-owner/run/listed.rs`): the list the sequences read, a takeover's
among them, the serving owner's list, and the lists of each owner of a range. Under a region it is `Volumes`
of `crates/kestrike-aws/src/ec2/volumes.rs`, the client the reconciler reads with, and no second one. Its
deadline for a call is the file's `listing_deadline_us`, the time the owner's periods were admitted with,
and its credentials are the instance role's, read through IMDSv2. The role of an owner's host needs the
right to describe volumes, `ec2:DescribeVolumes`, and no other right of the provider.

**No list in the other's place.** The file chooses once. A provider that gives no answer gives no list: a
takeover behind such a read goes on by the fence's marks, as its rule already says, and a serving owner's
poll observes no list. The configured listing stands in at no time.

**One identity.** Under a region no list of the file's is read, so nothing held the file's `attachment` to
the host: an owner whose file named another instance than its verified assignment started and served, while
its supervisor, which reads the host's key by the file's value, was turned down and sealed no report for
that child. A start under a region now compares the file's instance with the instance of the verified
assignment ahead of its first write of the failover store, and a difference ends it there with a line that
names both. Without a region nothing changes: the configured listing names the file's instance, and the
listing's check compares it.

**One cutoff.** The client's deadline bounds the exchange, and the reply is read into a list behind it. The
owner's reader therefore takes one cutoff, the file's `listing_deadline_us` behind its entry, and reads its
clock again once the list is whole: a list that is whole behind the cutoff is no list. A fresh start and a
resumed first start, which ask no age of their list, so act on none that took longer. The cutoff stands in
the owner's reader alone. The zone service's reader, the takeover's rule on a late list and the serving
owner's adoption keep their code, and the cutoff bounds what is accepted, not how long a reply is read.

**What stays.** The takeover's rule on its list, the fence and the owner's poll stand as they were; this
change moves no line of them. A start offers its line of the list ahead of its first write of the failover
store, and under the configured listing the line says that the run is no evidence of what a provider
reports. The offer is no delivery: an absent line shows nothing, and a run is counted under a list only
where its line is there. A takeover's read of its list offers two
lines to standard error, with the shard, the attempt of the tenure it would take and the instant. The
second states the time since the ask, the count of the list's records, each instance in its proper form and
the count of every other record, or that no usable list was read, with no cause, since the reader gives
none. So a record of a run can tell a takeover that read a list from one that read none. The takeover
measures the whole read, both offers included, which can only make a list count as late that returned in
time.

Reason: the takeover of a lost owner's host reads a list ahead of its compare-and-swap, and a list that the
configuration states can never show the lost owner's attachment, so a lab run under it exercises neither the
refusal nor the retry.

Limits. No case asks the provider: the cases over the provider's replies run against a stand-in in the
client's own crate, under a deadline of an owner's kind, and the owner binary's cases hold which list a file
chooses, the client's settings as the owner's maker hands them over, the cutoff, the compare and the lines,
over a stand-in where the maker hands those settings over. The one expression of the binary that builds the
real client, over the production wire and the instance role's credentials, is called by no case and is held
by reading. The start asks the provider nothing, so it proves no right to describe volumes; the operator
reads the list once ahead of a run.

Under a region the provider's list can retire a healthy owner, which the configured listing never did, and
the owner's poll stands as it was. The former owner's attachment that the provider still lists behind a
takeover retires nobody: its entry reads ended behind the fence's mark, and an ended entry's instance is
expected state. Two roads are left. An instance whose entry the record holds gone retires the owner at one
list that shows it; the zone loop turns an entry gone only behind two whole listings a settle time
apart that omit the instance, and what that gives the owner's poll is what
`crates/kestrike/src/failover/reconcile.rs` states at GONE-AFTER-CLEAN-LISTINGS and no more: the owner's
list was asked for behind the earlier of those two listings. The owner can read a list that still holds
the instance directly ahead of the zone's second clean listing, read the record that says gone beside that
list, and ask for the retirement, though no list behind the second clean listing ever showed the instance.
The owner withdraws on what it saw. That is the safe answer, and no proof that an attach landed late.
That road rests on a premise no place of this tree states: how long the provider's list can lag behind a
detach. An instance that no attach or ended entry of the volume's record binds retires the owner at the
first list it judges, and so does the own instance or an admitted one listed twice, so whoever builds a lab
cell attaches no further instance to the volume unless the
record holds an entry that binds it. The compare of the list with the record ahead of a run is the
operator's and no check of the start. No count, no wait and no second look is added to the poll: an owner
that looked again
would serve on beside a disk that another host may hold.
[Sizing a zone](../sizing.md#what-each-owner-and-each-standby-takes) holds the table of the former owner's
entry, and the case
`failover::poll_tests::a_former_owner_s_listed_instance_retires_the_new_owner_only_once_its_entry_reads_gone`
holds it. A run under a region shows what the list held at the reads its lines name, and nothing of that
lag.
