# 2027-01-01. `status.json` keeps the last refusal by succession until a run admits a directory, and stays at format 14

The document states the member `directory_refused`: the rule of the last
refusal by succession and the SHA-256 of the refused bytes, or `null`
where the run keeps none (`KeptRefusal` in
`crates/kestrike-reconciler/src/status.rs`, `left` in
`crates/kestrike-reconciler/src/base.rs`). A tick that could not read the
directory file, or refused it by a check, leaves the member in place, and
`directory_read` still states what that tick saw.

Reason: the entry of 2026-12-29 in `docs/DECISIONS.md` has a run refuse
the file that the run before it refused, while the file's bytes are the
same. The refusal stood in `directory_read` alone. One later tick that
could not read the file wrote the document without it, and the next run
admitted the same bytes as its first directory.

On every tick that admits no directory, a run that took a refusal over
also states the counts of lost volumes and stale entries that it took with
it, as one run's loop does. Before, it stated them on the ticks that read
the refused bytes alone, so an unread tick would hand a third run zeros.
The counts are the last ones known: they show no new loss, and the zeros
behind the next admission show no recovery.

The format does not rise, against the entries of 2026-12-24 and 2026-12-27
under which it rose for each new member. Reason: a build of today refuses
a document of format 15, so behind a rollback its start would forget every
refusal and admit the refused file, also where the last tick had read it.
At format 14 that build ignores the member and keeps what it keeps now.

What this gives up: a reader cannot tell by `format` whether a build
states the member. It tells by the member itself: absent is unread, `null`
is none kept. The one reader in this repository that acts on the member, a
run at its start, takes a document that lacks it by its `directory_read`,
as before, and reads `null` as no refusal whatever `directory_read` states.
`check` and `install` read the same document under `--prior`: they refuse
one whose member has another shape, and take nothing else from the member.

Left as it was: a file of other bytes is the next run's first directory,
also where it breaks the same rule.
