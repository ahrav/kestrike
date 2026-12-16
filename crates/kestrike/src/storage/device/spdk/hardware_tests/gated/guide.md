# The gated owner on a cell

Read this before you run, or change, a case of `storage::device::spdk::hardware_tests::gated::commands` on a cell
of the network-disk kind (`ebs` in the code), or the gate file of an exercise that starts one. The cell's usage
text, which a gated case prints with each exit of 2, states the cell's own variables and records; this guide
states what the gated module adds. `prepare` prints its own inputs between its reason and that text.

## What the cell must supply

A cell starts the gated cases `prepare` and `start` with `env`, one `NAME=VALUE` word for each input, the test
executable of the `kestrike` library target, `--ignored`, `--exact`, the case's full name and `--nocapture`. The
gated `start` runs the case `owner` as its transient unit. An executable that holds no case of the name runs
none and exits 0, so a step counts as run by what its case prints beside its exit status.

The gate file of the exercise `power-interruption`, which the cell holds outside this repository, lists the
steps of one cycle. In order they are `wipe`, `prepare`, `start`, `fill@instant`, `!interrupt`, `!await`,
`!start`, `check`, `stop` and `release`; `@instant` and the mark `!` are that file's own notation. `prepare`
takes the same place, behind the wipe and ahead of the first `start`, in a cycle of any exercise that starts
the cache's own owner.

- **`wipe`** removes every entry of the state directory: the host-local record `authority`, the cache's other
  entries beside it (a retained refusal `authority-refused-*` among them), the cell's own records and the soak
  store's directory. It runs only once no command or owner still uses the state directory: no unit of the cycle
  is active, no command holds the owner lock, and the cell's `stop` and `release` have ended as the cell's usage
  text states them. A custody mark that holds `stop` at 1 is that text's to clear, and no wipe's. A wipe beside
  a held owner lock removes the lock's name, `bind.lock`, under its holder, and the next command then locks a
  new file that does not exclude that holder. Where the cell cannot establish that the directory is unused, it
  leaves every entry as it stands. The state directory stands on the host's system disk.
- **`prepare`** runs the case `storage::device::spdk::hardware_tests::gated::commands::prepare` once in a cycle,
  behind `wipe` and ahead of the first `start`. A gated open reads the state directory's host-local record in its
  preflight and is refused `local` without it; this case is the one command that lays that record on a cell.
  Both starts of a cycle run with one list of words, so the writer is a step of its own. Its inputs:

  | Variable | Value |
  | --- | --- |
  | `KESTRIKE_CELL_STATE` | the state directory, by the cell's rule for its path, the room for `/owner.sock` included |
  | `KESTRIKE_CELL_INSTANCE` | the owner host's instance ID: `i-` and 8 or 17 lowercase hexadecimal digits |
  | `KESTRIKE_CELL_VOLUME` | the volume's ID as the mappings file records it: `vol-` and 1 to 17 lowercase hexadecimal digits. The cell's other kinds read the same variable in their own forms. |
  | `KESTRIKE_CELL_ATTACHMENT` | the control-plane attachment ID: 1 to 63 bytes of ASCII letters, digits and `-_:./` |

  The case opens the state directory once, behind the cell's rule and following no final link, as `start` does,
  and syncs each directory that holds a name of its path, so the directory's own name is durable ahead of the
  record. Through that descriptor it takes the state directory's owner lock and lays the record with the
  repository's own writer, under the pair a gated open demands, the gate fixture's own. It reads the record
  back from the same directory, releases the lock, prints one line, `AUTHORITY` and the binding it laid as a
  JSON object, and exits 0. The record is laid where the case exits 0 and its line stands in its output. Where
  the path comes to name another directory behind that open, a link at its last name among them, that
  directory takes no entry. The open takes the path as it resolves at that moment, so a directory that took
  the last name, or a link above it that was retargeted, between the rule's read and the open leads it to a
  directory the rule never read. The case therefore checks the opened directory itself ahead of the lock file:
  its owner and mode, its own path outside `/run`, ancestors of that path that no other user can write, and
  the device directory's exclusion. `start` and the cell's `check` hold the directory they open by its owner
  and mode: a directory that passes both, and that the path came to name between the rule's read and their
  open, takes their records.

  It lays once: beside an `authority` entry that stands when it looks, readable or not, it leaves that entry as
  it stood and exits 1. The second `start` of a cycle so meets the record the first met, and a record lost
  between the two starts stays lost: the second open is refused `local`. Both hold for a cycle that runs its
  steps in the order above, among commands that take the owner lock. The case cannot tell a wiped directory
  from one whose record the cache removed, and its write replaces an entry that a writer outside the lock
  places between its look and its write.

  It exits 1 as well where it cannot take the owner lock, where the local record's check refuses the state
  directory, where its look cannot tell whether an entry stands, where the write returns an error, where the
  record does not read back and where its line does not print. Exit 1 rolls nothing back. Behind a line that
  does not print the record is laid; behind a record that does not read back, and behind a write error, the
  entry may stand. A second `prepare` then exits 1 beside that entry until `wipe` runs. On an exit of 1 the
  cell cuts the cycle. It begins the next at `wipe` only once no command or owner still uses the state
  directory, as that step demands. An exit of 1 for an owner lock the case cannot take, which prints
  `the owner lock: WouldBlock`, shows a command or an owner that holds the directory: the cell ends that
  holder or waits for it, by the `stop` and the `release` of the cell's usage text, and wipes nothing while it
  holds.

  A record does not read back in three cases. The case ran under a file creation mask that clears an owner
  bit, which leaves the entry another mode than 0600. Or a retained refusal of the cache for the same words,
  an entry `authority-refused-*`, outlived the wipe, which removes every entry of the state directory, the
  cache's own among them. Or a writer outside the owner lock removed the entry behind the write, and then no
  entry stands.

  It exits 2, ahead of the owner lock and with no entry written, for a word it cannot take, where the check of
  the state path against the cell's device directory (`/var/lib/kestrike-cell`) cannot read that directory or
  `/var/lib` for a cause other than an absent entry, for a caller that is not root or whose PID namespace does
  not read as the host's, a lookup that fails included, and for a state directory the cell's rule refuses or
  the case's hold refuses: a path that names a link or no directory by then, a directory of another owner or
  mode, a failed sync of a directory that holds one of the path's names, and an opened directory whose own
  path stands under `/run`, has an ancestor another user can write, or overlaps the device directory. These
  checks come first, so a word the case cannot take exits 2 beside a standing record as well. Taking the
  owner lock can create `bind.lock`, which stays.

  The case checks the form of its words. An instance or a volume other than the one the mappings file records
  is laid all the same, and the first `start` then refuses the open as `local`. The attachment is compared
  with nothing: a gated open takes the laid record's own, so any word of the form passes.
- **`start`** and **`!start`** run with one list of words: the variables of the cell's usage text.
- **`release`**, the cell's act of that name, is the cycle's last step: the cache's own owner leaves a
  reservation on the volume that no gated case releases.
- The exercise sets `KESTRIKE_CELL_KEYS=32` on each command that reads the pattern: both starts, `fill` and
  `check`. The workload file gives the pattern's classes and weights and no key count. Unset, the count is
  2048, which a gated `start` refuses with 2.
