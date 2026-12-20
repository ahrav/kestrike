# The lab host: `kestrike-owner init` and `reset`

Read this guide before you build, provision or reset a lab host, and before you change the lab module of
`kestrike-owner` (`crates/kestrike-aws/src/bin/kestrike-owner/lab.rs`), the provision
(`crates/kestrike/src/host/provision.rs`) or the owner's configuration loader
(`crates/kestrike/src/host/config.rs`). `docs/runbooks/failover/RB-activation.md` states what the two words
refuse, what they write and remove, and the three conditions a lab build stands under. This guide states the
order of a lab host's day, the keys of the configuration file and what the day leaves.

## The binary

A default build of `kestrike-owner` prints one refusal and exits 2 whatever its arguments. The build that
answers `init` and `reset` is the lab build. Its one setter on this tree is the lab step of the `workspace`
lane: `bash scripts/rust-lane.sh workspace` runs the lane, and its step `lab-owner` builds the binary into the
lane's target directory with `-lab` behind its name, which the lane prints on its line that begins `lab:`. The
binary stands at `debug/kestrike-owner` below that directory, stays on the host that built it, and prints its
lab line first on every invocation. A build that receives the lab cfg from another place ends at the kernel
crate's lab guard, and on aarch64 a build whose flags come from the environment without
`-C target-feature=+lse` first ends at the kernel crate's line on the `lse` target feature.

## The order of a day

1. `kestrike-bind` binds the volume (`docs/runbooks/failover/RB-bind-volume.md`). The bind writes the
   mappings record into the state directory. `init` signs for the volume that record names and requires a
   record of this instance and this boot, so a bind comes first after every boot.
2. The configuration file is written once (the next section). `init` and `reset` read it and never write it.
3. `kestrike-owner init --config FILE` reads the host's instance and boot, reads the host's zone from the
   instance metadata service, takes the state directory's owner lock and writes, each only where absent, the
   principal key file, `host.key` and `assignment`. It prints which of the three it wrote and which it kept. A
   second run changes no byte.
4. `kestrike-owner reset --config FILE` begins a lab cycle: it removes the entries of the store directory
   `soak-store`, the `authority` record and the retained records beside it, and prints the count. It keeps the
   three files of `init`, the mappings and the lock's file.

The statuses of both words: 0 for a command that ran to its end, 2 for a command line or a configuration that
is refused, ahead of the owner lock, and 1 for every other end.

## What the day leaves

`init` writes two of the three files that the admission of an attach reads in the state directory: `host.key`
and `assignment`. The third, the host-local record `authority`, is written by the local-record step of a
fresh acquisition (`OwnerLock::prepare_fresh` and `FreshRecords` in `crates/kestrike/src/bind/authority.rs`).
On a cell the gated case `prepare` lays it
(`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/guide.md`). Behind `init` alone the connect
preparation ends at `Record`, and behind that step at its first attempt it returns the binding of the lab
assignment.

## The volume ahead of a cycle

`reset` removes host files and reads no byte of the volume. The store's sessions start again behind it, and a
start over a volume whose root area holds a root of the earlier cycle is refused with `StaleSession` while its
session is at or below that root's. Each start takes the next session, so a volume that an earlier cycle of
N starts left as it was refuses N starts behind a `reset` and is opened by the next one with the earlier
cycle's roots. A `StaleSession` behind a `reset` therefore states that the volume was left as it was, and a
further start is no remedy. The remedy that `kestrike-soak` prints with `StaleSession` speaks of a store that
was lost; behind a `reset` the store was emptied on purpose and the volume is the part to change.

The wipe of the volume ahead of a cycle is the operator's act, between the `reset` and the first start; no
command of this tree makes it and no code checks it. Three texts state what a partial wipe leaves. The gated
guide (`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/guide.md`, "What the device must hold
ahead of a cycle"): over a root area of zeros, bytes 0 to 32,767 of the device, a start formats anew and opens
cold, and a zeroing of bytes 0 to 36,863 reaches none of the delta blocks and payload an earlier cycle wrote
behind them. The remedy of `StaleSession`: zeroing the root slots leaves the volume's payload records under
sessions a new store issues again. The remedy of a format mismatch admits a zeroing of the root area under
the store that last attached the volume alone, whose next session is above every session the leftover
payload records carry; a `reset` ends that store. A wipe that covers every byte an earlier cycle wrote
satisfies all three.

## The configuration file

One `key=value` line a field, `format=1` first, each key once, and no other line: an empty line and a line
with no `=` are refused by their line number, and so is a key with a space beside its `=`. The file is a
regular file of the caller or of root, closed to group and others, of at most 65,536 bytes, at an absolute
path below directories that no other user can write. A refusal names the key or the line number and quotes
no value.

| Key | Value | Judged by |
| --- | --- | --- |
| `format` | `1`, on the first line | the loader |
| `state` | absolute path of the state directory, outside `/run` and `/var/run`, with no `..` | the loader |
| `keys` | absolute path of the principal key file, which `init` writes | the loader, then the provision's places |
| `endpoint` | the owner endpoint's identifier, 0 to 4,294,967,295 | the loader |
| `port` | the owner's base port, 0 to 65,535 | the loader |
| `client.<n>` | `<principal>@<IPv4 address>:<port>`; `client.0` and each next number with no gap, at most 862 | the loader |
| `put` | the principals granted PUT, joined by `;`, or empty | the key source: each is a client, once |
| `hugepages` | absolute path of the hugepage directory | the loader |
| `no_iommu` | `0` or `1` | the loader |
| `registrant_max` | 1 to 65,535 | `ReservationLimits::new`, `Bounds::new` |
| `retry_max` | above 0 | `Bounds::new` |
| `window_us` | microseconds, above `report_period_us + report_deadline_us + clock_error_us` and above `report_deadline_us + view_us + max(listing_deadline_us, 2 × store_deadline_us) + 2 × store_deadline_us` | `Bounds::new`, `Periods::new` |
| `report_deadline_us` | microseconds, above 0 | `ReservationLimits::new`, `Bounds::new` |
| `report_period_us` | microseconds, above 0 | `Bounds::new` |
| `clock_error_us` | microseconds, 0 or more | `Bounds::new` |
| `preempt_deadline_us` | microseconds, above 0 | `ReservationLimits::new` |
| `view_us` | microseconds, above `2 × store_deadline_us + max(listing_deadline_us, store_deadline_us)` and at most 2,500,000 | `Periods::new` |
| `listing_us` | microseconds, at least `view_us`, with `listing_us + listing_deadline_us + max(listing_deadline_us, store_deadline_us) + store_deadline_us` below 120,000,000 | `Periods::new` |
| `store_deadline_us` | microseconds, above 0 | `Periods::new` |
| `listing_deadline_us` | microseconds, above 0 and at most 1,000,000 | `Periods::new` |
| `volume_bytes`, `keys_max`, `object_bytes` | whole numbers; the loader holds each to its type alone | the storage constructors, at a start |
| `attachment` | the instance ID of the owner's own attachment record | the loader |

A refusal of a constructor prints the keys it was handed and one word of its own, as
`Periods([...], Deadlines)`; the constructor's documentation in the source states the rule behind the word
(`crates/kestrike/src/host/duties.rs`, `crates/kestrike/src/failover/bounds.rs`,
`crates/kestrike/src/storage/device/reservation.rs`).

A file the loader accepts, with the paths of one host:

```
format=1
state=/var/lib/kestrike/owner-1
keys=/etc/kestrike/owner-1.keys
endpoint=7
port=4000
client.0=11@10.0.0.11:4100
client.1=12@10.0.0.12:4101
put=11;12
hugepages=/dev/hugepages
no_iommu=1
registrant_max=8
retry_max=3
window_us=10000000
report_deadline_us=100000
report_period_us=90000
clock_error_us=1000
preempt_deadline_us=200000
view_us=50000
listing_us=1000000
store_deadline_us=5000
listing_deadline_us=6000
volume_bytes=1073741824
keys_max=1024
object_bytes=1048576
attachment=i-0123456789abcdef0
```
