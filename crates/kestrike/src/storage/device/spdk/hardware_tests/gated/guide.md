# The gated owner on a cell

Read this before you run, or change, a case of `storage::device::spdk::hardware_tests::gated::commands` on a cell
of the network-disk kind, or the gate file of an exercise that starts one. The cell's usage text, which every
gated refusal prints, states the cell's own variables and records; this guide states what the gated module adds.

## What the cell must supply

A cell starts each case as the other gated cases are started: `env`, one `NAME=VALUE` word for each input, the
test executable, `--ignored`, `--exact`, the case's full name, `--nocapture`.

The steps of one cycle of an exercise that starts the cache's own owner are, in order: `wipe`, `prepare`, `start`,
`fill@instant`, `!interrupt`, `!await`, `!start`, `check`, `stop`, `release`.

- **`wipe`** removes the state directory's entries: the host-local record `authority`, the three records
  `cell-writes`, `cell-trip` and `cell-reading`, the cell's own records and the store stand-in. The state
  directory stands on the host's system disk.
- **`prepare`** runs the case `gated::commands::prepare` once in a cycle, behind `wipe` and ahead of the first
  `start`. A gated open reads the state directory's host-local record in its preflight and is refused `local`
  without it, and no other command of the repository lays one on a cell. Both starts of a cycle run with one list
  of words, so the writer is a step of its own and no part of `start`. Its inputs:

  | Variable | Value |
  | --- | --- |
  | `KESTRIKE_CELL_STATE` | the state directory, as every cell command takes it |
  | `KESTRIKE_CELL_INSTANCE` | the owner host's instance ID: `i-` and 8 or 17 lowercase hexadecimal digits |
  | `KESTRIKE_CELL_VOLUME` | the volume's ID as the mappings file records it: `vol-` and 1 to 17 lowercase hexadecimal digits |
  | `KESTRIKE_CELL_ATTACHMENT` | the control-plane attachment ID: an identifier of 1 to 63 bytes |

  The case holds the state directory's owner lock and lays the record through the repository's own writer, under
  the fixture pair a gated open demands. It prints one line, `AUTHORITY` and the binding it laid as a JSON
  object, and exits 0. It lays once: beside a standing `authority` entry, readable or not, it writes nothing and
  exits 1, so the second `start` of a cycle meets the record the first met and a lost record is never hidden. It
  exits 1 as well where another holder has the owner lock or the write is refused, and 2 for a word it cannot
  take or a state directory the cell's rule refuses.
- **`start`** and **`!start`** take the same words. With an instant they also take `KESTRIKE_CELL_ARM` and
  `KESTRIKE_CELL_INSTANT`, stated below.
- **`release`**, the cell's act, is the cycle's last step: the cache's own owner leaves a reservation on the
  volume that no command of the repository releases.
- The exercise's workload gives 32 keys.

## The two words

| Variable | Value |
| --- | --- |
| `KESTRIKE_CELL_ARM` | `event`, or unset: the gated `start` and its owner read `KESTRIKE_CELL_INSTANT`. `control`: they read no instant, whatever that word holds. |
| `KESTRIKE_CELL_INSTANT` | unset, or one of the nine names below. Another word exits 2. |

The nine names are `activation-write`, `root-slot-write`, `root-slot-landed`, `segment-write`, `segment-landed`,
`header-write`, `header-landed`, `suffix-write` and `suffix-landed`. `root-slot-landed` is the point of a kind with
no activation record; on the network-disk kind `start` exits 2 for it.

Under `event` with an instant, `start` hands both words to its owner's unit. Under `control`, and with no
instant, the unit gets neither word: it unsets both, and the tenure runs the base's composition and leaves none
of the three records. A refusal of the instant's word prints the gated module's text of the two words ahead of
the cell's usage text.

## The writes record

`cell-writes` stands in the state directory. The cycle's first tenure under an instant, the one that finds no
`cell-writes`, creates it and runs with the recording wrapper inside the cap of its driver. A later tenure of the
cycle finds the record and runs the base's composition. A `cell-writes` of another run or cycle, or one that
opens with no header, is a refused input: `start` and the owner exit 2.

Each line is one JSON object, appended and synced before the act it states:

| Line | Members | Written |
| --- | --- | --- |
| header | `record` (`cell-writes`), `form`, `run`, `cycle`, `ordinal`, `authority` (`gated`), `coverage` (`store`), `instant`, `piece` (4096) | at the record's creation, synced with the directory |
| a write passed on | `write` (the write's number in the tenure), `start`, `len`, `sha256` (one digest for each piece of 4096 bytes; a last shorter piece has its own) | ahead of the write's submission to the device |
| a refused write | `refused` (the write's number), `reason` | behind a submission the device refused |
| a completion handed to the cache | `completed` (the write's number), `status`, `ok` | ahead of the completion's hand-over |
| a read of a root slot | `read` with `start` and `len` | ahead of the read's submission |

A line that cannot be appended and synced latches the record. The wrapper then refuses every write ahead of the
device, hands the cache no write's completion, and the tenure does not count as served: the owner ends 1.
