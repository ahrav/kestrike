# The gated owner on a cell

Read this before you run, or change, a case of `storage::device::spdk::hardware_tests::gated::commands` on a cell
of the network-disk kind (`ebs` in the code), or the gate file of an exercise that starts one. The cell's usage
text, which a gated case prints with each exit of 2, states the cell's own variables and records; this guide
states what the gated module adds.

## What the cell must supply

A cell starts each gated case with `env`, one `NAME=VALUE` word for each input, the test executable, `--ignored`,
`--exact`, the case's full name and `--nocapture`.

The exercise's gate file, which the cell holds outside this repository, lists the steps of one cycle of an
exercise that starts the cache's own owner. In order they are `wipe`, `prepare`, `start`, `fill@instant`,
`!interrupt`, `!await`, `!start`, `check`, `stop` and `release`.

- **`wipe`** removes the state directory's entries: the host-local record `authority`, the record `cell-writes`,
  the cell's own records and the soak store's directory. The state directory stands on the host's system disk.
- **`prepare`** runs the case `storage::device::spdk::hardware_tests::gated::commands::prepare` once in a cycle,
  behind `wipe` and ahead of the first `start`. A gated open reads the state directory's host-local record in its
  preflight and is refused `local` without it; this case is the one command that lays that record on a cell.
  Both starts of a cycle run with one list of words, so the writer is a step of its own. Its inputs:

  | Variable | Value |
  | --- | --- |
  | `KESTRIKE_CELL_STATE` | the state directory, as every cell command takes it |
  | `KESTRIKE_CELL_INSTANCE` | the owner host's instance ID: `i-` and 8 or 17 lowercase hexadecimal digits |
  | `KESTRIKE_CELL_VOLUME` | the volume's ID as the mappings file records it: `vol-` and 1 to 17 lowercase hexadecimal digits. The cell's other kinds read the same variable in their own forms. |
  | `KESTRIKE_CELL_ATTACHMENT` | the control-plane attachment ID: 1 to 63 bytes of ASCII letters, digits and `-_:./` |

  The case holds the state directory's owner lock and lays the record through the repository's own writer, under
  the pair a gated open demands, the gate fixture's own. It prints one line, `AUTHORITY` and the binding it laid
  as a JSON object, and exits 0.

  It lays once: beside a standing `authority` entry, readable or not, it writes nothing and exits 1. The second
  `start` of a cycle so meets the record the first met, and a record lost between the two starts stays lost: the
  second open is refused `local`.

  It exits 1 as well where it cannot take the owner lock, where the local record's check refuses the state
  directory, where the write returns an error and where its line does not print. It exits 2 for a word it cannot
  take, for a cell device directory (`/var/lib/kestrike-cell`) that does not read, for a caller that is not root
  in the host's PID namespace and for a state directory the cell's rule refuses.

  The case checks the form of its words. An instance or a volume other than the one the mappings file records
  is laid all the same, and the first `start` then refuses the open as `local`.
- **`start`** and **`!start`** run with one list of words: the variables of the cell's usage text and, with an
  instant, `KESTRIKE_CELL_ARM` and `KESTRIKE_CELL_INSTANT`, stated below.
- **`release`**, the cell's act of that name, is the cycle's last step: the cache's own owner leaves a
  reservation on the volume that no gated case releases.
- The exercise's workload gives 32 keys (`KESTRIKE_CELL_KEYS`).

## The two words

| Variable | Value |
| --- | --- |
| `KESTRIKE_CELL_ARM` | `event`, or unset: the gated `start` and its owner read `KESTRIKE_CELL_INSTANT`. `control`: they read no instant, whatever that word holds. |
| `KESTRIKE_CELL_INSTANT` | unset, or one of the nine names below. Another word exits 2. |

The nine names are `activation-write`, `root-slot-write`, `root-slot-landed`, `segment-write`, `segment-landed`,
`header-write`, `header-landed`, `suffix-write` and `suffix-landed`. `root-slot-landed` names the completion of a
cold open's second write into the root area, the point of a kind with no activation record; the network-disk kind
holds one, and its `start` and owner exit 2 for the word.

Under `event` with an instant, `start` hands both words to its owner's unit. Under `control`, and with no
instant, the unit gets neither word: it unsets both, and the tenure runs the base's composition and leaves no
`cell-writes`. A refusal of the instant's word prints the gated module's text of the two words ahead of the
cell's usage text.

## The writes record

`cell-writes` stands in the state directory, on a local filesystem whose data sync makes an append durable, over
a disk that honors a flush. The cycle's first tenure under an instant, the one that finds no `cell-writes`,
creates it and runs with the recording wrapper inside the cap of its driver. The record covers that tenure alone:
its header states the start's ordinal. A later tenure of the cycle finds the record and runs the base's
composition. Under an instant, a `cell-writes` of another run, cycle or instant, or one that opens with no
header, is a refused input: `start` and the owner exit 2. A creation that fails leaves the open refused with the
code `writes`.

Each line is one JSON object, appended and synced at the point its row states:

| Line | Members | Appended and synced |
| --- | --- | --- |
| header | `record` (`cell-writes`), `form`, `run`, `cycle`, `ordinal`, `authority` (`gated`), `coverage` (`store`), `instant`, `piece` (4096) | at the record's creation; its line feed follows the sync of the file and of the directory |
| a write passed on | `write` (the write's number in the tenure), `start`, `len`, `sha256` (one digest for each piece of 4096 bytes; a last shorter piece has its own) | ahead of the write's submission to the device |
| a refused write | `refused` (the write's number), `reason` | behind a submission the device refused |
| a completion handed to the cache | `completed` (the write's number), `status`, `ok` | ahead of the completion's hand-over |
| a read that starts in the root area | `read` with `start` and `len` | ahead of the read's submission |

A reader takes the record by these rules. A last line without its line feed is an append the cut tore: its act
did not happen. The act of the last whole line may not have happened. A `write` with neither a `completed` nor a
`refused` line was in flight.

A line that cannot be appended and synced latches the record, which may then end in that line, whole or in part.
The wrapper then refuses every write ahead of the device, hands the cache no write's completion and reports the
device lost, and the tenure does not count as served: the owner ends 1. A read, and a refusal of the device,
pass on without their line.

