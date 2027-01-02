# A lab build of `kestrike-owner` answers `--version` with its source revision

A build of `kestrike-owner` under the lab cfg answers `--version` and
`-V`, where one of them is the first word and stands alone, with the one
line `kestrike-owner REVISION` on standard output, behind its lab line
on standard error, and exits 0. It calls `answer` of
`crates/kestrike/src/version.rs`, as the seven other programs do, and
reads its revision from `KESTRIKE_SOURCE_REVISION` of its build command
in a constant. A build whose command gave none answers
`kestrike-owner unrecorded`, names the variable on standard error and
exits 1, and a nonempty value of another form fails the build.

It prints no format line. Its word `format-set` prints the whole
declared set, and the rule of 2026-12-24 on format lines is for a
shipped binary, which a lab build is not.

With another word behind it, or behind another word, `--version` changes
nothing: such a command line gets the answer it got before. A word of
this program can open a device, and the meaning of a command line that
opens one does not turn on an option inside it.

Reason: on a test host the owner is a lab build, and its two companions
of the same build, `kestrike-bind` and `kestrike-inspect`, state their
commit. Nothing on the host showed the commit of the owner that serves
behind them, and an owner of an older commit that declares the same
formats read as the right one.

What it changes in `docs/DECISIONS.md`:

- The entry of 2026-12-26 that opens "`kestrike-bind`,
  `kestrike-client`, `kestrike-soak`, `kestrike-reconciler` and, in a
  lab build, `kestrike-owner` answer the word `format-set`" says that a
  lab build of `kestrike-owner` has no version word. This entry replaces
  that half sentence. The lab build still turns `format-set -V` down at
  status 2, as that entry states, and everything else in it stands.
- The entry of 2026-12-25 that opens "Each of the six binaries that
  answer `--version`" says that `kestrike-owner` keeps the answer of
  2026-12-24. For a default build it does; for a lab build this entry
  stands in its place.
- The entry of 2026-12-24 that opens "`kestrike-owner` gives no version
  answer" stands. Its ground is the default build, which would link the
  native libraries to answer. A lab build links them already.

What it does not show: the revision is the builder's statement of the
source, and no part of the build holds it against a repository. The word
says which commit a build says it is of. It does not show that the bytes
came from that commit.

Rejected: the program's SHA-256 beside the build's record as the only
witness. It shows the commit to a person who holds that record, and
nothing on the host alone.
