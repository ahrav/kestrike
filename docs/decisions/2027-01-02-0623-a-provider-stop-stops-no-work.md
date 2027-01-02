# 2027-01-02. A provider's content-filter or cyber-policy stop stops no work

The repository's owner made this decision on 1 January 2027, and asked on 2
January that the sentence in `AGENTS.md` follow it. His order is the file
`a-provider-stop-never-stops-work-and-feature-campaigns-do-not-close-until-done-20270101.owner.md`,
sha256 `233524c2193c6cdb6ad87efc5aa56134ffbbc927b8c9cd3afc0bcedb20959ff6`, kept with
the campaigns' records outside this repository. Its words on a stop:

> - For a content-filter or cyber-policy stop, send the same task,
>   unchanged, to a different provider at once. Do not send it again to
>   any provider that stopped it.
>
> [...]
>
> - If every provider stops a task, hold only that change. Give it an
>   owner and reach the same result by another design. There is no limit
>   on how many authors may try.
> - Never reword, split or disguise a request to pass a filter. A stop
>   for any other named harm stays closed. A change still needs one
>   complete independent review and passing checks.

On 2 January he amended it in the file
`amendment-a-release-goes-in-with-one-review-and-no-worse-than-installed-and-an-unnamed-rejection-goes-once-to-another-provider-20270102.owner.md`,
sha256 `159c92694eea3c0bdee785dace2c2dd2a1e58f1f0cead52cae9e09035f18fc72`. Its words on
a stop:

> 3. If a provider rejects a request without naming a reason, send it
>    unchanged, once, to a different provider. If that also ends without a
>    reason, reach the result another way. A named harm other than content
>    filter or cyber policy stays closed.
> 4. Nobody has to send stopped work against their own judgment. Where a
>    lead declines, the software or another team does it. [...]

The order of the providers and their models stands in the first file.

**The rule.** Where a model provider stops a request by its content filter or
its cyber policy, the same task goes, unchanged and at once, to a different
provider. It does not go again to any provider that stopped it. Nobody rewords,
splits or disguises a request to pass a filter. The next new piece of work starts
in a new session on the normal first-choice model. Where every provider stops a
task, that change alone is held, gets an owner, and its result is reached by
another design.

**A rejection without a reason.** It goes on unchanged to one different provider,
once. If that send ends without a reason too, nobody sends the request again, and
its result is reached another way: by a test, a proof, a model check or another
design. Where the second end names a content filter or a cyber policy, the rule
above holds from there.

**What stays closed.** A stop or a model's own refusal for any other named harm,
and a refusal by this project's own guards. Each is reported with the path of its
record, and other work goes on. Secrets and frozen paths keep their rules: a task that may not
touch one may not touch it at another provider either.

**Who sends.** Nobody has to send such a task against their own judgment. Where
one declines, a program or somebody else does it.

**What a change still needs.** One complete review by a model of another family
than its author's, and every check that the change needed before.

Reason: a filter's stop on ordinary engineering work left faults of this
product without an author and changes without a review.

This replaces the sentence of `AGENTS.md` under "In this repository" that had
stood since 22 December 2026: "A run or a step that a safety classifier stops is
blocked on purpose: it stays stopped, you report it as stopped with the path of
its record, and you go on with other work."
It reads now: "Where a provider stops a request by its content filter or cyber
policy, send the same task, unchanged, at once to a different provider, never
again to one that stopped it; never reword, split or disguise it. A request
rejected without a named reason goes on the same way, once; if that ends without
a reason too, reach the result another way. A stop or a model's refusal for any
other named harm stays closed, and so does a refusal by our own guards: report
it with the path of its record, and go on with other work."

To make room under the file's bound of 32,768 bytes, the sentence of `AGENTS.md`
on where the no-Python rule runs moved, word for word, to "Where the rule runs"
in [Tools](../agents/tools.md#where-the-rule-runs).

**What this leaves as it is.** The entry of 2026-12-28 in
[Decisions](../DECISIONS.md) on the retry budget of 0 in `campaign-perf/` gives
the replaced sentence as its reason. The budget, the page
`campaign-perf/policy.md` and the case that holds them change by a change of
that contract.
