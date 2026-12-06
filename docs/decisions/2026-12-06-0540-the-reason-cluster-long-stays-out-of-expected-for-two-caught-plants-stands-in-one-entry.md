The reason `cluster-long` stays out of `expected` for two plants that a scripted history catches stands in this entry,
which completes
`docs/decisions/2026-12-05-2221-a-ready-fill-s-publication-on-a-lost-volume-is-judged-by-a-scripted-history-under-its-own-rule.md`
for `r06-lost-publication` and
`docs/decisions/2026-12-05-2234-a-scripted-history-catches-the-plant-of-a-get-admitted-behind-its-cancel.md` for
`r02-cancel-fresh`. Each of the two belongs to the change that set its plant's `miss_cause` to `null` and so removed the
evidence sentence that held the reason, and neither names `cluster-long`. The reason is one for the two plants, as their
records stated it: `cluster-long` has no passing run on the unpatched head at the default counts. A catch needs a
suspect whose seed passes on the unpatched head, as the header of `scripts/plant-runner.py` states, so the profile can
give none, and by the guide its `no_pass` in a planted sweep blocks a miss; each plant keeps other expected profiles.
Each record's last evidence sentence stated the reason beside the trace that showed the profile's runs execute planted
code. For `r02-cancel-fresh`: "a trace at the entry of the planted `ServeCore::cancel` fired in all 170,539
`cluster-long` runs swept, each of them a call to `cancel`, and `cluster-long` stays out of `expected` because the
profile has no passing run at the default counts". For `r06-lost-publication`: a scratch trace ahead of the planted
`is_lost` check of `WritableFill::publish` panicked in all 493,086 `cluster-long` runs on the code of commit c6a14e9f1,
and "`cluster-long` stays out of `expected`, although each of its traced runs reaches the planted check, because the
profile has no passing run at the default counts". `r03-grant-refusal` needs nothing here:
`docs/decisions/2026-12-06-0046-a-scripted-history-catches-the-plant-of-a-get-admitted-after-its-grant-refusal.md` holds
its reason. Reason: `docs/agents/simulation.md` puts the reason for a left-out profile in the plant's evidence sentence
or, where the plant's `miss_cause` is `null`, in the decision entry of the change that made it so, and a landed entry
stays as it landed, so what the two entries lack stands in a new entry that names them. One entry holds the two because
the reason is one rule applied twice. Without it, no committed text says for these two plants why a profile whose every
traced run executes the planted code is absent from `expected`, and the next scratch trace at a planted line would bring
the question back.
