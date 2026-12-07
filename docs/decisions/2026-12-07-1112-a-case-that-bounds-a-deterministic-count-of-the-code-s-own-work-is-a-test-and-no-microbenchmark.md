A case that asserts a stated bound on a deterministic count of the code's
own work on a made input, with the counter in the test file and none in the
code under test, no clock read and no figure printed or written but the
message of a failed assertion, is a test of that code's cost and stays
beside the function's other cases. It is no microbenchmark. The entry of
2026-12-03 21:30 says "A microbenchmark stays outside in every form", and
`AGENTS.md` ("What gets committed") names a microbenchmark as one that
"times or counts one step or one path in isolation": both name a measure
that yields a figure for a reader, which is a bench target, a timing, or a
count that a run prints or writes, and such a measure stays outside in
every form, as that entry says. A case of this entry meets five conditions.
The count is of the code's own work on a made input and is equal at every
run. The case states the bound it asserts, and it passes or fails. It reads
no clock, and it prints or writes no figure but the message of an assertion
that fails. The counter stands in the test file, and the code under test
holds none. The case runs in the ordinary suite beside the function's other
cases. The two cases of `scripts/test-verify-receipts.py` that bound the
readings of `gated_groups` are of this form, and `AGENTS.md` states the
five conditions in one sentence behind its microbenchmark sentence. The
campaign's lead chose so on 7 December, on two reviews of pull request 3107
that read that sentence on the two cases, as a reading of the owner's words
behind the entry of 3 December, which were on benchmarks, profiling output
and research artifacts. Reason: a change of a tool's cost that leaves its
answers equal has the count as its one failing case. `gated_groups` gives
equal answers before and after the change for issue 3100, so with the
counts out that change has no test. By the lead's ruling the owner asks
that a change to production code guarantee no performance regression, and a
bound in the ordinary suite is that guarantee for the function. `main`
holds a case of the same form since 4 December, landed behind the entry of
3 December: `test_a_line_that_holds_many_names_costs_the_judge_its_length`
of `scripts/test-select-tests.py`, a counter around `named_on` under an
`assertLessEqual` on a linear bound.
