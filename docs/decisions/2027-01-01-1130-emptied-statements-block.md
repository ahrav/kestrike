# The weakened-test scan blocks a proof that keeps its name and states less

On 2027-01-01 `scan-weakened-tests` took the class `statement-emptied`. It
blocks a change under which a Kani harness, a GenMC kernel, a Loom case or a
property of a TLA+ or Quint model keeps its name and asserts less, until a
`Weakens-Test` line gives the reason.

Reason: the five proof lanes hold a statement by its name and its outcome. Each
of them was run with one statement emptied under its name, and each stayed green
for at least one: a harness with its five assertions gone and its covers kept, a
check of one GenMC kernel and the last two of another, a Loom case with no assertion
behind its threads, an invariant that reads `TRUE`, a value that reads `true`. The
scan printed the class `assertions-removed` for some of them, and that class
never blocks.

- `assertions-removed` keeps printing for every Rust file and blocks nothing. An
  ordinary test that asserts less meets no new stop, unless its module holds a proof.
- The class counts assertions and conjuncts. It holds no digest of a text, so a
  change of a proof's wording asks for no line.
- A count of checks in the Kani declaration that falls is the same finding, so the
  reason stands in the change also where nobody runs the lane.
- It takes an assertion of a text with the same text as none, and reads no other
  meaning. A check that guesses at meaning stops right changes.
- A conjunct that moves to another property of the same case is a right change that
  the class blocks. The line's reason names the property.
- A model that its reader refuses at the head ends the scan only where its names counted
  something at the base. A Kani declaration that is no JSON at the base is a finding, so
  the change that repairs it lands with a reason.

Limit: no count of the repository need show a narrower assumption, a smaller set
under a quantifier, a thread joined ahead of the read it should race, or a weaker
condition in a standing assertion. Another control of the same proof can refuse one,
and none is there for each. A review reads for them. The class is a reading
of text and no parser: a form that it does not see gets a cure where a proof of this
repository has that form and the cure is a few lines, and its clause in the guide
otherwise.
