# 2027-01-02. A lab owner whose file names a region reads the provider's own list of its volume's attachments

A lab build's owner reads the list of its volume's attachments from the provider where its configuration
holds the key `region`, and from its configuration where the file holds no such key. The entry of 2026-12-17
on the configured listing (`LabListing`) stands for a file without the key, with its limit: no run under
that listing is evidence that a control plane reports the loss of an attachment.

**The setting.** `region=<name>` is an optional key of the owner's file
(`crates/kestrike/src/host/config.rs`), in the form of the reconciler's `region`: the name of the region
whose EC2 endpoint is asked. It names no credential. It stands under the lab cfg alone: a build without the
cfg refuses the key by its name, as it refuses `store_call_us`. The loader holds the value to the form in
which the provider's client takes a region, and a case holds that each form the loader admits builds the
client's settings. A region beside `owners` above 1 is refused as `RegionOfRanges`: the owners of one device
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

**What stays.** The takeover's rule on its list, the fence and the owner's poll stand as they were; this
change moves no line of them. A start under the configured listing says, ahead of its first write of a
record, that the run is no evidence of what a provider reports. A takeover's read of its list offers two
lines to standard error, with the shard, the attempt of the tenure it would take and the instant, and the
second names the instances the list held or the reason no list was read, so a record of a run can tell a
takeover that read a list from one that read none.

Reason: the takeover of a lost owner's host reads a list ahead of its compare-and-swap, and a list that the
configuration states can never show the lost owner's attachment, so a lab run under it exercises neither the
refusal nor the retry.

Limits. No case asks the provider: the cases over the provider's replies run against a stand-in in the
client's own crate, under a deadline of an owner's kind, and the owner binary's cases hold which list a file
chooses, the client's settings and the lines. The lines of the binary that build the client over the
production wire and the instance role's credentials are held by reading.

Under a region the provider's list can retire a healthy owner, which the configured listing never did, and
the owner's poll stands as it was. The former owner's attachment that the provider still lists behind a
takeover retires nobody: its entry reads ended behind the fence's mark, and an ended entry's instance is
expected state. Two roads are left. An instance whose entry the record holds gone retires the owner at one
list that shows it again; the zone loop turns an entry gone only behind two whole listings a settle time
apart that omit the instance, and the poll reads a list that shows it again as an attach that landed late.
That road rests on a premise no place of this tree states: how long the provider's list can lag behind a
detach. An instance that no attach or ended entry of the volume's record binds retires the owner at the
first list it judges, so whoever builds a lab cell attaches no further instance to the volume unless the
record holds an entry that binds it. No count and no dwell is added to the poll: an owner that looked again
would serve on beside a disk that another host may hold.
[Sizing a zone](../sizing.md#what-each-owner-and-each-standby-takes) holds the table of the former owner's
entry, and the case
`failover::poll_tests::a_former_owner_s_listed_instance_retires_the_new_owner_only_once_its_entry_reads_gone`
holds it. A run under a region shows what the list held at the reads its lines name, and nothing of that
lag.
