# 2026-12-31. The client case of the profile `end-to-end` takes the run's plan file as an eleventh input and names it to the pair program

The one case of the hardware profile `end-to-end`,
`net::host_pair_tests::end_to_end::the_client_holds_a_measured_run_against_the_baseline`,
reads an eleventh variable, `KESTRIKE_END_TO_END_PLAN`. It stands directly
behind `KESTRIKE_END_TO_END_SAMPLES` in `inputs` of the case in
`scripts/hardware-profiles.json` and in `INPUTS` of
`crates/kestrike/src/net/host_pair_tests/end_to_end.rs`. Its value is the
path that the settings file gives for the plan file. The case starts the
pair program with `--plan` and that path, directly behind
`--samples-sha256` and its digest, and never opens the file. This adds to
the entry of 2026-12-29 under "Measurement cell" in
[Decisions](../DECISIONS.md) that opens "The hardware manifest holds the
profile `end-to-end`"; every word of that entry stands.
`hardware_profiles_sha256` of `verification/readiness/failover.json` is the
SHA-256 of the manifest that holds the input.

Reason: without `--plan` the pair program's record of a driver's file holds
no `plan_sha256`, and the value rules of the kind
(`verification/measurement/targets/value-rules-io2-served.md`, "Inputs of a
value") refuse such a record. The settings file names the plan, but it
holds the credential and the case never opens it, so the path reaches the
case as a variable of its own, as the path of the samples file does.

**What follows the manifest's bytes.** `REPLAYED` of
`crates/kestrike-tools/src/hardware_lane/recorded_tests.rs` is the blob id of
the manifest that holds the input. Three recorded documents change where a
case holds them to the committed manifest: its SHA-256 in
`crates/kestrike-tools/src/hit_gate/command_recorded.json` and in
`crates/kestrike-tools/src/measurement_frame/recorded_report.json`, and in
`crates/kestrike-tools/src/recovery_packages/command_recorded.json` the
manifest's text, its SHA-256 and the campaign id derived from that. In the
measurement frame's document the one member `manifest_sha256` changes, set
to the SHA-256 of the manifest's bytes and taken from no rendering; its
recorder was not run again.
`crates/kestrike-tools/tests/hardware_lane_command_recorded.json` stays as
it was: its rows replay over the manifest that the document itself holds,
and no case holds that manifest to the tree's.

**What this does not give.**

- No read of the case holds the variable to the path in the settings file:
  the operator names the one file in both. The pair program holds the file
  it is given, line by line, to the plan that the workload file yields for
  the run that the samples file's header names. A samples file states no
  plan that its driver read, so `plan_sha256` names the file that the pair
  program was given.
- The case reads the plan file at no time, so its second read of the
  record, the workload file and the targets file (INPUTS HELD) does not see
  a plan file that changes during the run.
- No run on a pair of hosts stands behind this decision. Every platform row
  of the profile reads `pending`, and the cases of the client case run
  stand-in children.
