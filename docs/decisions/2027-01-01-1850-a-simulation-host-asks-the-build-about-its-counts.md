# 2027-01-01. A simulation host asks the build about an assignment's counts before the copy takes force

The entry of 2026-12-23 on the profile probe, in
[the decision record](../DECISIONS.md), left counts, cluster fields and the
manifest to the sweep. Its reason for the probe was that a document which
names a profile a build cannot sweep fails on every host at once. A count
that the build refuses does the same: a mistyped key, a value below what a
listed history needs, or a new build that no longer takes an old key. The
hosts then put the copy in force, drop the one that worked and sweep nothing
until a person stores another document.

So a probe of a document with `counts` passes each as `--set KEY=COUNT` to
`campaign sim capabilities`, and a probed pair holds the counts beside the
build and the profiles. A refusal keeps the copy in force, as for a profile,
and `assignment_error` names the count.

**One function freezes for both.** `manifests_of` in
`crates/campaign-supervisor/src/campaign/seeds.rs` freezes the profiles, their
controls and the listed histories for a sweep before it writes anything, and
`sweepable` asks it for the probe. A range rule in `sim-host` would be a second
owner of the listing's bounds, so the document's own check still passes a count
of 0, which the build refuses.

**Without `--set` the command judges the profiles alone, as before.** A runner
of an earlier build asks that way, and the default counts that a freeze would
then judge are not the ones its sweep takes. So the other refusals of a sweep
stay with the sweep where a document sets no count.

**A launcher that predates `--set` is asked twice.** It answers the counts with
its usage text, and one that takes `--profile` must not lose its profile rule
by it. Its counts stay unjudged with no note: this is how every build stood
until now, and a note would put each host that sets a count into a warning
until the next build. The second question is deleted once every build that an
assignment names comes from a commit whose launcher takes `--set`.
