# Sizing a zone

This page is for the person who has to say how many owners, volumes and hosts
a workload needs. It states what one owner holds, what each owner and each
standby takes, what a client reaches and what a zone cannot do. Each figure
is the start plan's (`crates/kestrike/src/host/plan.rs`) or a constant that
the text names. The case
`host::plan::sizing::tests::the_sizing_page_states_the_plan_s_figures` of the
test target `failover_unit` reads this page and fails where a figure differs
from the code.

**What exists today: no default build starts an owner.** `kestrike-owner`
refuses every invocation with exit status 2 unless it is built under the cfg
`kestrike_lab`, which no manifest, Cargo configuration, workflow or unit file
sets (`crates/kestrike-aws/src/bin/kestrike-owner/main.rs`). The takeover and
the volume replacement that this page describes run in test builds and lab
builds alone, and the reconciler service observes and plans with no store
write and no mutating provider call
([the reconciler guide](agents/reconciler.md)).
[What production use still needs](agents/hosted-client.md#what-production-use-still-needs)
lists the gates. So this page sizes a zone that no shipped program starts.
No run on a device stands behind a figure here: each is what the plan
computes. The page states no throughput and no latency.

## What one owner holds

An owner's start is planned from three keys of its configuration:
`volume_bytes`, `keys_max` and `object_bytes`. `keys_max` is the key count
the owner is sized for: the layout's entries, its delta blocks and the floor
of free slots follow from it. Maintenance evicts down to the lesser of
`keys_max` and the objects that the volume's units hold.

```sh
kestrike-inspect plan --volume-bytes 68719476736 --keys-max 1817674 --object-bytes 20000
```

The command builds the plan of the three values and opens no device. Its
line `rest` gives the most objects that rest, its line `engine` the engine
charge beside its budget, and its line `layout` the `units`, `slots`,
`slot_units` and `entries` of the volume record's layout with its delta
blocks. For a sizing that the plan refuses it prints the plan's refusal and
exits 1.

The table gives, for a volume size, the largest `keys_max` that the plan
admits and, at that count, the most objects that rest for four values of
`object_bytes`. One key more is refused at the engine budget. Each count of
objects is the rule's upper bound, which a fresh volume reaches: free space
in separate runs holds fewer, and no volume was filled for this page.

| Volume | Most `keys_max` | 4,096 | 20,000 | 65,536 | 253,888 |
| --- | --- | --- | --- | --- | --- |
| 4 GiB | 1,835,006 | 434,249 | 173,696 | 51,083 | 13,780 |
| 16 GiB | 1,831,865 | 1,831,865 | 802,903 | 236,144 | 63,717 |
| 20 GiB | 1,830,690 | 1,830,690 | 1,012,641 | 297,832 | 80,363 |
| 64 GiB | 1,817,674 | 1,817,674 | 1,817,674 | 976,397 | 263,468 |
| 256 GiB | 1,760,922 | 1,760,922 | 1,760,922 | 1,760,922 | 1,062,471 |
| 1 TiB | 1,533,920 | 1,533,920 | 1,533,920 | 1,533,920 | 1,533,920 |

- **The plan admits a `keys_max` under two million, and a lower one on a
  larger volume.** The storage's memory, with its index, is charged to an
  engine budget of 268,435,456 bytes, which no key sets. The charge grows
  with the keys and with the volume's units, so a larger volume leaves room
  for fewer keys.
- **A larger volume holds no more objects once the keys bind.** In the column
  of 20,000 bytes the units bind on 4 GiB, on 16 GiB and on 20 GiB. From
  64 GiB on the count is `keys_max`, and the rest of the volume stays empty.
- **The volume has a ceiling of its own near 2 TiB.** The warm load's guard
  holds one bit for each object slot and each unit of 4 KiB, and the plan
  holds it to 67,108,864 bytes. At 1,024 keys a volume of
  2,199,023,484,928 bytes plans, and one of 4,096 bytes more is refused.
- **The largest object an owner stores is 253,952 bytes, metadata and body
  together,** which is one extent's payload. An `object_bytes` of 253,888
  leaves room for the 64 bytes of the metadata cap. A larger `object_bytes`
  still plans, with fewer keys: 366,371 on 16 GiB at 1,048,576 bytes. The
  owner then refuses each fill of two extents or more. The command prints
  the size the storage places as `placed_bytes`.

A workload of more objects than one owner rests takes more owners, whatever
the volume size. No count of owners lifts the largest object.

## What each owner and each standby takes

A shard has one owner and, for a takeover, one named standby on another
host. Each of the two is an owner process of its own
(`crates/kestrike/src/lib.rs`), which derives its role from the records, and
each takes:

- one dataplane network interface, bound to that process;
- one CPU that its thread polls on, and a second permitted CPU for its
  recovery helpers and its store lane;
- an attachment of the shard's volume, a Multi-Attach io2 volume that both
  hosts attach;
- memory: an engine charge inside the engine budget; a start budget of
  1,073,741,824 bytes, which bounds what the start's stages, the volume's
  attach and the endpoint charge; and hugepages for an arena of 39,845,888
  bytes, 19 pages of 2 MiB at a `registrant_max` of 8.

No build runs a standby's wait today: a lab build of `kestrike-owner` whose
records name its host standby ends with exit status 7
(`crates/kestrike-aws/src/bin/kestrike-owner/run/exits.rs`). The list is what
the host composition gives a waiting standby
(`crates/kestrike/src/host/mod.rs`).

A directory's `host_roles_max` bounds the roles of one host, its owned shards
and its standby entries together. `HOST_ROLES_MAX` gives it as 10, and
`standbys_per_host_max` bounds the standby entries at 6 by default
(`crates/kestrike/src/failover/zone_loop/config.rs`). The zone loop counts
roles. It reads no interface count and no CPU count of a host, so set
`host_roles_max` no higher than the network interfaces of the instance type
less the one the host keeps for itself, and no higher than the CPUs the host
can give one each.

## What a client reaches

A client process reaches one owner
([One owner a process](agents/hosted-client.md#one-owner-a-process-and-what-one-owner-holds)),
and an owner's plan admits 2 clients
(`host::plan::tests::a_client_count_the_endpoint_refuses_is_refused_with_the_clients_key`),
so at most 2 client processes read one owner. A service that reads N owners
runs N client processes on its host, each with a network interface, an arena
and a polling CPU of its own. Which owner holds a key is the service's to
decide: the shard number a client declares places no key. So no service
reads a zone as one cache through one client.

## A tenure without a standby

A tenure records its changes in the layout's delta blocks: 1,027 for a sizing
of 256 keys or more, and 259 for one of 64 keys. A PUT's publication, an
invalidation, an eviction and an expiry are each a change, and one client's
changes, a round trip apart, take a block each. With a standby named in the
shard record the owner rolls, a planned restart, ahead of the last block.
With none it does not roll: at the last block each PUT ends failed, and each
removal that needs a record is refused, until the process stops. The next
incarnation holds the delta blocks again
(`host::plan::tests::a_tenure_at_its_journals_bound_refuses_puts_and_restarts_warm_on_its_objects`).

## Invalidated keys

A shard's coverage keeps the key and the version interval of each
acknowledged invalidation as an entry of 48 bytes (`ENTRY_LEN` in
`crates/kestrike/src/storage/cache/coverage.rs`) in one of its `B` store
pages, each of at most `C_page` bytes. Coverage never shrinks, and a page
past `C_page` is written saturated, which refuses every version of every key
on it. Both values are fixed when the shard is created
(`crates/kestrike/src/failover/records.rs`), so they are chosen once, for the
shard's life.

Two bounds hold the distinct keys that a shard invalidates over its whole
life, and the lower one binds:

- **The pages.** They hold at most `B x C_page / 48` such keys before they
  saturate, fewer where a key holds several intervals.
- **The start budget.** A warm start charges a copy of the coverage's table
  to the start budget, beside its other charges (`Planned::of` in
  `crates/kestrike/src/storage/volume/warm.rs`). The plan holds no page
  count, so nothing holds that copy to the room the other charges leave
  (`crates/kestrike/src/host/plan.rs`). Where the budget does not hold it,
  the volume's attach refuses the start (`AttachError::Envelope`) or the warm
  load ends unfit (`Volume::refuse_unfit`). This page gives no count for
  this bound: the room shrinks as the sizing's entries and the journal's
  blocks grow, and no case holds a figure for it.

No document names the rate at which a service invalidates distinct keys:
whoever creates a shard needs that figure first.

## When a host or a volume is lost

- **A host.** The shard's named standby takes the shard over on the same
  volume. [The durability guarantees](durability-guarantees.md) state what a
  write keeps across it. The shard then has no standby until the zone loop
  designates one. The loop admits 16 new attach starts in 600 s, and a shard
  that has no standby for 600 s raises the alarm `no-standby-past-target`.
- **A volume.** The zone loop replaces it, 1 replacement at a time in the
  zone, and the shard starts cold on the new volume: the objects of the lost
  volume are gone. The new volume takes the zone's one `replacement` layout
  ([Configuration file](agents/reconciler.md#configuration-file)), and an
  owner refuses a volume whose layout differs from its plan's. So every
  shard of a zone is planned with one `keys_max` and one extent count of
  `object_bytes`, from which the layout follows.

[The failover runbooks](runbooks/failover/README.md) hold the operator's
steps for both.

## What a zone cannot do

- Serve a service as one cache: a client process reaches one owner, and the
  service places each key.
- Hold an object above 253,952 bytes with its metadata, whatever the count
  of owners.
- Rest more objects on a larger volume once the keys bind.
- Record more than 1,027 delta blocks of changes in one tenure, which ends
  by a roll only where the shard record names a standby.
- Release an invalidated key's entry: coverage never shrinks, and a
  saturated page refuses its keys for the shard's life.
- Move a shard to a standby or replace a volume in a default build.

## A worked example

For 200,000,000 objects of 20,000 bytes: an owner on 64 GiB rests 1,817,674
of them, so the workload takes 111 owners with every slot full and no room
for skew. That is 111 volumes of 64 GiB, 222 processes with a standby for
each shard, and 111 client processes on each host of a service that reads
them all. 4 volumes of 1 TiB rest 6,135,680 objects, under 4 percent of the
workload.
