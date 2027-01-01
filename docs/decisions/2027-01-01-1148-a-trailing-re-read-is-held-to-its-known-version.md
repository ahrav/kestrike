# 2027-01-01. A coverage re-read that no step applies is held to its page's known version

`Fencing::shown` (`crates/kestrike/src/storage/cache/coverage.rs`) judges a page reply as
evidence, behind a refused reply of its job. It now answers a store regression for the
awaited re-read of a page under the tenure's own fence that passes the form check and
stands below the version the fencing knows for that page, or at that version with another
value. Before, it asked such a page the successor rule alone. `Fencing::regressed` is the
one predicate of that rule and of the version test: `Fencing::reread` asks it of a re-read
that a step applies, and `Fencing::shown` of an awaited one that it looks at as evidence.

`Owner::cover_evidence` reports the answer to the serving authority as `Cause::Regression`,
and an authority that still serves withdraws under it. So one job can end with two different
answers. Where its first reply is malformed under the tenure's own fence and a later one
is such a page, the fencing latches `Withdraw::Malformed` and the authority withdraws for
the regression. The evidence replaces no latch and becomes no known page and no write basis.

Reason: a page job ends at its first refused reply. One version of a page holds one
value and versions never fall, so a page behind that reply that breaks the version test
contradicts a page that the store acknowledged or returned. An error that stands earlier
in the job must not hide that from the authority, whose cause the host's report can carry.

The order of the answers is that of the applied step. A fence below the tenure's is a
regression and a fence above it is `Withdraw::NewerFence`, whatever the page's form. Behind
the fence comes the form check, and behind that the predicate.

Limits:

- A page under the tenure's own fence that fails the form check shows nothing, also where
  its bytes contradict the known page at its version. The step that applies such a page
  refuses it for its form, and that refusal gives the authority no cause.
- A page read for an obsolete step shows nothing, and an unavailable re-read holds no page
  to compare. A regression that the store client itself returned is shown whatever its step.
- The host's own store client holds a mark of each page's version and refuses a page below
  it first. `Fencing::shown` passes that regression on, and the client withdraws under
  its own alarm as well. The fencing meets a page below its known version only through a
  client whose mark admits it.
- The answer withdraws an authority that still serves. It restores no lost entry, and the
  next tenure's fencing starts with no known page.
- The cases run over the store double.

The entry of 2026-12-26 in `docs/DECISIONS.md` on the re-read behind a coverage write
describes the applied re-read and stays as it stands; this entry adds the reply that no step
applies.
