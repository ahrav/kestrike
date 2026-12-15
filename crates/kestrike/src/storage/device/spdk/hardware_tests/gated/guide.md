# The gated owner on a cell

Read this before you run, or change, a case of `storage::device::spdk::hardware_tests::gated::commands` on a cell
of the network-disk kind, or the gate file of an exercise that starts one. The cell's usage text, which every
gated refusal prints, states the cell's own variables and records; this guide states what the gated module adds.

## What the cell must supply

A cell starts each case as the other gated cases are started: `env`, one `NAME=VALUE` word for each input, the
test executable, `--ignored`, `--exact`, the case's full name, `--nocapture`.

The steps of one cycle of an exercise that starts the cache's own owner are, in order: `wipe`, `prepare`, `start`,
`fill@instant`, `!interrupt`, `!await`, `!start`, `check`, `stop`, `release`.

- **`wipe`** removes the state directory's entries: the host-local record `authority`, the cell's own records and
  the store stand-in. The state directory stands on the host's system disk.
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
- **`start`** and **`!start`** take the same words.
- **`release`**, the cell's act, is the cycle's last step: the cache's own owner leaves a reservation on the
  volume that no command of the repository releases.
- The exercise's workload gives 32 keys.
