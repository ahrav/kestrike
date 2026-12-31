# 2026-12-30. Find the Quint upload by the start of its artifact's name

The admission of the receipt verifier finds the `evidence-quint` upload by the
start of its artifact's name: `QUINT_UPLOAD` of
`crates/kestrike-tools/src/verify_receipts/admit.rs` takes a step only where
`evidence-quint-` stands directly behind the key `name:` that follows the line
`with:`.

This is a change to what the tool checks, under the entry of 2026-11-27 on
what a port keeps, and it replaces one sentence of the entry of 2026-12-21 in
[Decisions](../DECISIONS.md) on the path list of that upload, "The notice's
wording and the step the pattern finds are unchanged.": the notice's wording
stands, and the step found is the first one whose name opens with those words.

Blanks alone stand ahead of the key on its line, and the name follows the key
in one of two forms: folded, on the line behind `name: >-`, as the committed
workflow writes it, with blanks, tabs or a comment behind that mark or none,
and plain, on the key's own line, as the recorded workflows of the verifier's
replays write it. Reason: the pattern opened with the words and asked nothing
ahead of them, and the admission answers from its first match, so a step ahead
of the real one whose name only ends in the words, as `backup-evidence-quint-`
does, answered for the Quint upload by its own path list.

What a caller sees: such a step gives no answer, whether a `-` or a blank
stands ahead of the words, and a workflow whose only step of that shape bears
such a name ends the admission in the crash that says the workflow holds no
`evidence-quint` upload step of the shape this checkout reads, where it
answered by that step's list.

A name folded behind another mark than `>-` is in neither form and ends there
as well. The committed workflow holds the words in one place, the real step,
so its answer is yes as before, and no recorded row of a replay changes. The
limits that the entry of 2026-12-21 states for the path list stand.

The pattern reads the workflow as text: the line `with:` ahead of the key
keeps out a `name:` of another mapping, as of a step's environment, but it
does not ask which action the step uses, nor whether the lines stand in a
script's text, and it compares no indentation, so a `name:` that stands beside
a `with:` with nothing below it answers as well: such lines with such a name
and such a list ahead of the step would answer in its place; the tree holds
none.

The case:
`the_admission_answers_from_the_upload_step_whose_name_opens_with_the_quint_upload_s_words`
of `admit_tests.rs`.
