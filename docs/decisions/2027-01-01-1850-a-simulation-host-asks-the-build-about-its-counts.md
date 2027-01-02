# 2027-01-01. A simulation host asks the build about an assignment's counts before the copy takes force

The entry of 2026-12-23 on the profile probe, in
[the decision record](../DECISIONS.md), left counts, cluster fields and the
manifest to the sweep. Its reason for the probe was that a document which
names a profile a build cannot sweep fails on every host at once. A count
that the build refuses does the same: a mistyped key, a value below what a
scheduled history needs, or a new build that no longer takes an old key. The
hosts then put the copy in force, drop the one that worked and sweep nothing
until a person stores another document or a build that takes the count is
handed out.

So a probe of a document with `counts` passes each as `--set KEY=COUNT` to
`campaign sim capabilities`, and a probed pair holds the counts beside the
build and the profiles. A refusal keeps the copy in force, as for a profile,
and `assignment_error` holds the reason that the listing's check gives.

**The promise.** The answer is what the listing would refuse a fresh sweep of
these profiles, with their scheduled controls and histories. Of several faults
it names one, and the sweep can name another. It says nothing of
the sweep's cgroup, its root directory or the progress stored there.

**One function freezes for both.** `manifests_of` in
`crates/campaign-supervisor/src/campaign/seeds.rs` freezes the profiles, their
controls and the scheduled histories, and a sweep asks it ahead of binding
fresh progress, of writing a profile's manifest and of its first run.
`sweepable` asks it for the probe. A range rule in `sim-host` would be a second
owner of the listing's bounds, so the document's own check still passes a count
of 0, which the build refuses.

**The probe freezes the greatest root that a campaign can draw.** A run's root
is its seed, any number of 64 bits but 0, whose digits take room in the
recorder, and the campaign that gives it is not known at the probe. An answer
for one root would be kept as the answer for all. What is given up: counts
within one chunk of the recorder's limit can be refused, though the roots of one
campaign can fit, and a listing whose roots end below that one is refused for
every document with counts.

**Without `--set` the command judges the profiles alone, as before.** A runner
of an earlier build asks that way also for a document with counts, and the
command cannot tell it from one that asks for a document without any. So the
other refusals of a sweep stay with the sweep where a document sets no count.

**A launcher that predates `--set` is asked twice about a document with
counts.** It answers the counts with its usage text, which opens standard error
and comes with no stated reason. Behind a warning or another line that text is a
refusal, and no second question follows. A launcher that takes `--profile` must
not lose its profile rule by its answer to the counts, hence the second question.
The counts stay unjudged and no warning names them: this is how every build
stood until now, and a note would put each host that sets a count into a warning
until the next build. On exit 2, with the protocol's single JSON object on
standard output, a stated reason is a refusal, whatever text stands beside it.
