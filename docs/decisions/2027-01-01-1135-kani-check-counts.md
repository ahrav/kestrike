# The Kani declaration holds each harness to its count of checks

On 2027-01-01 `verification/kani/expected.json` took the member `checks`, one
number for each declared harness. `judge-kani` refuses a declaration that leaves a
harness out of it and a run of a harness that makes another number of checks.

Reason: the judge held a harness to its covers and its unreachable checks, and
it read the count of checks without comparing it. `prefix_floor_formula` with its
five assertions gone and both covers kept made 16 checks where it makes 56, and
its profile was credited.

- Fewer checks are refused, and so are more. A count that rises unseen would let a
  later fall back to the old number pass.
- The number is a fact of a run: `judge-kani counts` prints it from the evidence of
  one whole run, also of one that the judge refused for a count, and refuses a run
  that is not whole. A 1 that an author writes by hand for a new harness of
  `argument_only` is the input of its first measurement and no measured count.
- A change of the code under proof can move the count with no change of a harness.
  Its author states the new number in the same change. That is the cost of the
  rule.

Limit: a count says how many checks a harness makes and not what they check. A
narrower assumption, a weaker condition and a value compared with itself can keep it.
