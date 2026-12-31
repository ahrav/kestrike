# 2026-12-31. Each artifact download of the workflows fails its step on a digest that differs

Both steps of `.github/workflows/agent-checks.yml` that download an artifact
pin `actions/download-artifact` at its release 8.0.0, the commit
`70fc10c6e5e1ce46ad2ea6f2b72d43f7d47b13c3`, and set that release's input
`digest-mismatch` to `error`: the step "This attempt's Quint shards" of the
job `quint`, whose download the Quint judge reads, and the step "This
attempt's lane evidence" of the job `rust-gate`, whose download the aggregate
reads. No other step under `.github/` downloads an artifact.

What a step does now: the action takes the SHA-256 of each archive as it
arrives and compares it with the digest that the artifact store lists for
the artifact. Under `error` it finishes its downloads and then fails the
step where an archive differed, naming each such artifact. The failed step
fails its job: the join's judge step does not start behind it, and the gate
job ends failed whatever its later steps print.

Reason: at release 7.0.0, the commit
`37930b1c2abaa49bbe596cd826c3c89aef350131` that both steps pinned until now,
the action wrote a warning for such an archive and passed the step, and it
read no input that asks for more. The join then judged the archive's files,
and the gate aggregated them, as it does for an archive that agrees with the
store. Such an archive was credited only where its files still passed every
check of the judge; the step now refuses it ahead of those checks. Release
8.0.0 is the oldest whose step fails. Its default for the input is `error`,
and the steps state the value so that they rest on no default.

What the setting leaves open: the action compares an archive only where the
store lists a digest for its artifact. For an artifact that the store lists
without one it compares nothing, writes nothing about it and passes the
step, at both releases. The setting holds a download to the store's digest
where the store gives one, and no text of this repository says that every
download is compared. The judges' own checks of an evidence tree, its
identity, run, attempt, command, case set and logs, decide credit as before.

What else the release changes for these steps, by its notes and its source:

- It unpacks a download only where the store answers that the download is a
  zip archive, by the content type of the response or by a download address
  whose path ends in `.zip`, and it writes any other download as one file.
  The release before it unpacked every download. No upload step of the
  workflows asks for an unarchived upload, so each artifact these two steps
  match is an archive, and an archive is unpacked where it was: into the
  download's path for one matched artifact, and into a directory of the
  artifact's name below that path for each of several. The store's answer
  for an archive stands in no source of the action; the action's own
  workflow at the release downloads archives and reads their files at those
  places. Where the store did not answer zip for an archive, one raw file
  would stand where the Quint judge and the aggregate read a tree. The judge
  reads five named files in each shard's directory and the aggregate a
  receipt in each artifact's directory, and each turns a directory without
  them away, so the fault would show as a failed job and credit nothing. No
  run of this repository had used this pin when the decision was made.
- It runs on Node.js 24, as the release before it did.
- Its second new input, `skip-decompress`, stays at its default, `false`.

Replaces: nothing. No entry of this record states the earlier pin. The
sentence of the entry of 2026-12-17 in [Decisions](../DECISIONS.md) on the
Quint join's evidence artifact, "The pinned download action gives each of
several matched artifacts a directory of its name", holds at this pin.

The case:
`each_download_step_fails_where_an_archive_differs_from_the_digest_the_store_gives`
of `crates/kestrike-tools/tests/rust_lane_workflows/mod.rs` holds each
download step of `.github/workflows/agent-checks.yml` and
`.github/workflows/hardware.yml` to the pin and the setting, and the two
workflows to those two steps.
