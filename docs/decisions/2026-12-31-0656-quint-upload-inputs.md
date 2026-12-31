# 2026-12-31. Find the Quint upload's name anywhere among its step's inputs

The admission of the receipt verifier finds the name of the `evidence-quint`
upload wherever it stands among the inputs of its step: `quint_upload` of
`crates/kestrike-tools/src/verify_receipts/admit.rs` takes the lines behind a
`with:` up to the first that stands no deeper than that key, and a `name:` of
them that stands as deep as their first key.

This replaces two sentences of the entry
[Find the Quint upload by the start of its artifact's
name](2026-12-30-1459-quint-upload-name.md): that the key `name:` follows the
line `with:`, and that the pattern compares no indentation. Its two forms of
the name and its other limits stand.

Reason: a comment behind `with:`, or another input ahead of the name, leaves
the same upload, and the admission ended in the crash that says the workflow
holds no such step. The indentation is what tells an input from a `name:`
inside another input's value and from one behind the inputs, so the wider
reading compares it.

What a caller sees: such a workflow answers by its own path list. A `name:`
that stands no deeper than its `with:` gives no answer, where it answered. The
committed workflow's answer is yes as before.

Limits: the reading is of the workflow's own shape and is no reader of YAML.
The path list still stands directly behind the name, an input in the form
`{ name: ... }` is not read, and which action the step uses is not asked.

The case:
`the_admission_answers_from_the_upload_step_whose_name_opens_with_the_quint_upload_s_words`
of `admit_tests.rs`.
