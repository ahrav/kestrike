# The game-day judge keeps a finding over a gap only where no missing row that its rule weighs undoes it

Date: 2027-01-01.

**Decision.** But for the late read under Limits, `gameday-judge` keeps a finding over a collected
file that starts late or ends early only where no completion that its rule weighs undoes it. A
completion adds rows that the files' spans in `coverage.json` leave out and changes no mark. The rule
is conditional on the reach: the judge reads the reach from the evidence as collected and weighs no
completion that would turn it. The origin rule follows it too: an interval above the bound breaches
the graded clause only over a baseline window that `origin.jsonl` covers whole. A guardrail is met by
kept findings alone.

**Reason.** A drain's input that started late could hide a missed drain, and a witness log that
started late a wrong first hit, though the collected rows prove them. A rule was read as if
observation ended at the earliest end of its files. A partial collection let a generation change, an
activation with no owner and an origin excess stand that the missing rows explain. A record that a
responder went past a stop condition has to rest on rows that no later collection contradicts.

**What it replaces.** The library differs from the reference judge over a gap. `GAPS` of
`crates/kestrike-tools/src/gameday/recorded_tests.rs` states the ten recorded rows that differ, by
what the library writes; the recording keeps its bytes.

**Limits.** For an activation with no owner, one-owner-per-tenure weighs a missing version only from
the earlier of the two windows' starts on: where the only version that names its host owner of that
tenure lies before that start and was not collected, a finding can stand that the missing row would
undo. The origin rule withholds an excess where its file can lack a request of the baseline window
ahead of the end of observation, also one that no missing request could undo. Where a file ends at the
last stamp of the version that a late read names, the judge can withhold a finding that stands
wherever that version lies. Where each completion contradicts a rule but one of them by an added row
alone, the rule reads unobserved. A version inside the file's span and within the clock error of the
stop counts as behind it where the read behind the stop names a version that can only precede the
file's span, while the judge over the fuller file compares stamps alone and can read unobserved.
