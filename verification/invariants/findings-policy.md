# Findings policy

The owner's words, from the enrollment's ticket.

- A confirmed defect gets a fix ticket in the run.
- The flaky-test policy of `docs/agents/ci.md` (the section "Lane evidence and flaky
  tests") applies.
- A confirmed finding of class 1 (correctness, safety, durability, security or liveness)
  is fixed on `main` by a follow-up change with its commit named, or its landing is
  reverted by a new revert commit.
- A class-2 finding is answered with its ground.
- A class-3 finding is filed.
