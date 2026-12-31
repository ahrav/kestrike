# 2026-12-31. The workload list of `io2-served` states three rows again, behind five repairs of its measuring files

`verification/measurement/targets/workload-io2-served.json` states the
SHA-256 of three of its 70 files anew, each as its file stands in the
tree where the row is stated:

- `crates/kestrike-tools/src/tools/measure_drive/driver.rs`, where a
  read-back that was not served now yields to every other stop of its
  turn;
- `crates/kestrike/benches/end_to_end/program.rs`, where the program
  now sets the write signals ignored ahead of its client's start, ends
  at status 1 or above behind a stop that held its release, and writes
  through files over duplicates of descriptors 1 and 2;
- `crates/kestrike/benches/end_to_end/settings.rs`, where the reader
  now holds `mappings` to its form.

The 67 other rows stand, no row is added and none is dropped, and no
size, rate, duration or seed moves. No other file under
`verification/measurement/` changes. The five entries of this day that
open with those repairs say what each changed.

Reason: between two seals a change to a listed file leaves its row off
the file until the rows are stated again, as the entry of 2026-12-24
under "Measurement tools" in [Decisions](../DECISIONS.md) on the tool
`workload-inputs` has it, and the entry
[of the list's 70 files](2026-12-31-0555-io2-served-workload-list.md)
says that a listed file which changes ahead of the kind's first seal is
pinned again ahead of that seal. The list file's own SHA-256 changes
with its rows, so a tape, a plan or a samples file made from the list
as it stood names another digest than this one.

Limits:
`bash scripts/tool.sh workload-inputs verification/measurement/targets/workload-io2-served.json`
printed nothing and exited 0 on the tree of this change, one run on an
aarch64 host. A seal is checked with `--commit` at the commit it is made
from, and this entry makes none. No measuring run was made for this
entry, and whether a run of the kind stood on the list as it was is not
read here.
