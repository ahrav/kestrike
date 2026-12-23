# A client host

One hosted client's dataplane runs as a unit of the service manager over
`kestrike-client`. The head comment of
`crates/kestrike/src/bin/kestrike-client.rs` states each step's rule. This
page gives what a host needs to run the unit.

## The unit

```ini
[Service]
Type=notify
User=root
LimitMEMLOCK=infinity
TimeoutStopSec=180
ExecStart=/usr/local/bin/kestrike-client serve --state /var/lib/kestrike/client/state --mappings /var/lib/kestrike/client/mappings --peer 10.0.2.7:7000 --shard 7 --pool packet-receive:1024x16384 --pool packet-header:508x4096 --pool read-response:1x16384 --page 2M --node 0 --reserve 600 --descriptors 256 --batch 8 --port 9000 --hugepage-dir /dev/hugepages --engine-bytes 67108864 --recovery-ms 30000 --teardown-ms 60000 --no-iommu allowed
```

`serve` sends `READY=1` once the dataplane is up, so the unit is
`Type=notify`. It runs as root with unlimited locked memory. The values of
`--peer`, `--shard`, `--node`, `--port` and `--no-iommu` above are examples:
each host states its own.

## The size words

The `--pool` and `--page` words above back the arena with nine pages of
2 MiB: 1,024 receive buffers of 16,384 bytes, 508 header buffers of 4,096
bytes and one response buffer of 16,384 bytes are 18,874,368 bytes, nine
times 2,097,152. A case of the crate reads the `ExecStart` line of this page
and holds its words to nine pages.

A pool's buffer length is a power of two of at least 4,096 bytes that divides
the page size. A start refuses any other length ahead of its first stage.

## Hugepages

Reserve, on `--node` and in the pool of the `--page` size, the arena's nine
pages and the environment's draw from the same pool. One device run read
2,112 free 2 MiB pages ahead of the start and 2,101 with the dataplane up:
nine for the arena and two for the environment. That is one run on one host;
a start records its own draw as `share` in its `end` record.

The counts are the host's. Keep the pool without surplus pages
(`surplus_hugepages` and `nr_overcommit_hugepages` of 0), and let no other
user of hugepages take or return a page between a start and its `check`.

## The stop timeout

The service manager counts `TimeoutStopSec` from the stop's signal to its
kill. Stops of a served client on one device host took 0.26 to 0.27 s, so
180 s bounds a stop on a slow device and is no expected time. A client whose
port's stop stays unproven parks, and that timeout can end the park. The
process's exit does not show the device contained.

## The directories

`--state`, the directory of `--mappings` and every directory above them are
root's or the unit's user's and writable by them alone. Each stands on one of
these file system types, by the `f_type` that `fstatfs` reports:

| File system | `f_type` |
| --- | --- |
| tmpfs | `0x1021994` |
| ext2, ext3, ext4 | `0xef53` |
| XFS | `0x58465342` |
| Btrfs | `0x9123683e` |
| F2FS | `0xf2f52010` |
| bcachefs | `0xca451a4e` |
| overlayfs | `0x794c7630` |

A refusal names the entry and the check it failed, with the owner, the mode
or the `f_type` the step read.

## The day's lines

`READY`, `END` and `RESULT` go to standard output. Lines that open with
`kestrike-client:` or `kestrike:` go to the error stream.

| Line | What it asks |
| --- | --- |
| `READY ... run=<id>` | Nothing. `run` is this start's identity. |
| `END ... run=<id> ... ok=true` | Nothing. |
| `END ... ok=false`, behind `the start ended otherwise than at 0: <fact>` | Read the fact. Run `check` once the process has exited. |
| `check: ok: the end record names run=<id> ...` | Hold `run` against the `END` line of the start you ran. Another `run` is an earlier start's: the start you ran wrote no record. |
| `check:record: no end record stands, and the ready record names run=<id> ...` | That start came up and ended with no `end` record: it was killed or it parked. Read the unit's journal. |
| `check:record: no end record and no ready record stand ...` | No start left a record. Read the line the start printed. |
| `check:record: the end record ...` | The entry is no record the program wrote. Read the rule the line names. |
| `check:running ...` | A start has not exited, a parked one among them, or another `check` ran. Run one `check` at a time, behind the unit's exit. |
| `check:state: --state: <entry> ...` | Correct the entry the line names. |
| `check:unequal ...` | The host's free pages differ from the start's first count. Find the other user of hugepages, or the pages that did not return. |
| `check:release ... the release held at <stage>` | The release did not run to its end. Read that start's lines in the unit's journal. |
| `check:start ...`, `check:first ...`, `check:count ...` | Read the fact the line names. |
| `the start failed: the mappings: <file>: the file was written on another instance ...` | `--mappings` names another instance's bind directory. Name the directory `kestrike-bind` wrote on this instance. |
| `kestrike: ... custody stays held until the host is contained` | The client parked with its port's stop unproven. Keep custody of the device, and reboot the host before a further `serve`. `docs/runbooks/failover/RB-bind-volume.md` reads this line. |
