# 2026-12-31. The shared performance driver and check take the kind `hdd`

The driver and the check of `campaign-perf/bench/` take a workload of the kind
`hdd` beside `ebs` and `nvme` (`Kind::of` in
`campaign-perf/bench/src/inputs.rs`). A workload of another kind is refused,
and the refusal lists the three. For `hdd` the check starts the measure's word
`kinds-measure` with `KESTRIKE_CELL_KIND` as `hdd`, in one of two forms that
it reads from the serial in `CAMPAIGN_PERF_VOLUME` (`cell` and `volume_id` in
`campaign-perf/bench/check/src/measuring.rs`):

- The serial is `vol` and one or more hexadecimal digits, as an `st1`
  volume's is. `KESTRIKE_CELL_VOLUME` is that serial, which the measure's
  binder reads as the volume ID, and `KESTRIKE_CELL_SERIAL` stays unset.
- Any other serial is taken as a directly attached disk's.
  `KESTRIKE_CELL_SERIAL` is the serial and `KESTRIKE_CELL_VOLUME` the constant
  cache name `vol-0`, as for `nvme`.

Every run of `hdd` takes the measure's compare `whole`, with `--compare whole`
and without it (`Kind::compare`).

Reason: the calibration record and the audit of `ebs-hit-path` bind the shared
driver and check by blob. A change of those files for a third kind behind the
unit's next enrollment would make its new records stale, so the kind goes in
ahead of that enrollment. The two forms are the two that the measure's binder
takes for the kind
(`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/binding/kinds.rs`).
The compare is `whole` because the measure reads that word where the variable
is unset, and `ebs` takes it. `nvme` takes `edges` in its timed runs for the
reason its entry gives, the harness's own compare on a local disk, and no run
has read that part on an `hdd` device.

This adds the third kind to the entry of 2026-12-27 in
[Decisions](../DECISIONS.md) that opens "One driver and one check serve two
performance contracts". What that entry states of `ebs` and of `nvme` stands
as written.

Limits: no contract of the tree states the kind.
`campaign-perf/bench/workload.json` states `ebs` and
`campaign-perf/nvme/bench/workload.json` states `nvme`, so a contract for an
`hdd` unit is a change of its own with its own entry. No run on an `st1`
volume or on a rotating disk stands behind this entry: in the cases a stand-in
prints the measure's lines. The check reads the form from the serial's
spelling alone.
